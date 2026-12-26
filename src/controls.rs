//! DesktopUI's compact control center, launcher and preference editor.
//!
//! Everything here is immediate-mode egui. Panels never perform side effects
//! themselves: they push [`Command`]s into an output list and the caller
//! decides what to do with them. Rendering alone must never change system state.
use crate::{
    settings::{DockEdge, DockStyle, IconShape, Mode, Settings, Theme},
    types::*,
    update_state::{Status as UpdateStatus, REPO},
};
use eframe::egui::*;
use std::{collections::HashMap, f32::consts::TAU, path::Path, path::PathBuf};
use zeroize::{Zeroize, Zeroizing};

#[path = "../Updates/changelog_ui.rs"]
mod changelog_ui;
#[path = "ui/desktop_settings.rs"]
mod desktop_settings;
#[path = "ui/launcher_grid.rs"]
mod launcher_grid;
pub use launcher_grid::{launcher, preload_launcher_wallpaper};
#[path = "ui/general_settings.rs"]
mod general_settings;
#[path = "ui/safety_settings.rs"]
mod safety_settings;
#[path = "ui/shortcut_settings.rs"]
mod shortcut_settings;
#[path = "../Updates/settings_ui.rs"]
mod update_settings;
pub(crate) use crate::settings_catalog::SettingsTab;
use crate::settings_catalog::{
    self as catalog, DesktopPage, GeneralPage, InfoPage, NavIcon, Section,
};
use desktop_settings::appearance_tab;
#[cfg(test)]
use desktop_settings::{dock_appearance_preview, reset_appearance};
#[cfg(test)]
use general_settings::reset_general;
use general_settings::system_tab;
#[cfg(test)]
use update_settings::update_status_ui;
use update_settings::updates_ui;

// ---------------------------------------------------------------------------
// Public layout constants
// ---------------------------------------------------------------------------

pub const WIDTH: f32 = 418.0;
pub const QUICK_WIDTH: f32 = 366.0;
pub const QUICK_HEIGHT: f32 = 443.0;
pub const QUICK_MEDIA_HEIGHT: f32 = 91.0;
pub const SETTINGS_HEIGHT: f32 = 484.0;
pub const DETAIL_HEIGHT: f32 = 484.0;
pub const LAUNCHER_HEIGHT: f32 = 640.0;
pub const LAUNCHER_WIDTH: f32 = 900.0;

// Private layout constants shared by every panel.
pub(crate) const PANEL_RADIUS: f32 = 16.0;
const PANEL_PAD: f32 = 16.0;
const MAX_LABEL_CHARS: usize = 160;

/// `ms-settings:` deep links used by the panels.
mod uri {
    pub const SETTINGS: &str = "ms-settings:";
    pub const TASKBAR: &str = "ms-settings:taskbar";
    pub const APPS: &str = "ms-settings:appsfeatures";
    pub const WIFI: &str = "ms-settings:network-wifi";
    pub const BLUETOOTH: &str = "ms-settings:bluetooth";
    pub const SOUND: &str = "ms-settings:sound";
    pub const DISPLAY: &str = "ms-settings:display";
    pub const NIGHT_LIGHT: &str = "ms-settings:nightlight";
    pub const AIRPLANE: &str = "ms-settings:network-airplanemode";
    pub const ACCESSIBILITY: &str = "ms-settings:easeofaccess";
    pub const LOCATION_PRIVACY: &str = "ms-settings:privacy-location";
}

/// Windows virtual-key codes for the accessibility shortcuts.
mod vk {
    pub const LWIN: u16 = 0x5b;
    pub const CONTROL: u16 = 0x11;
    pub const RETURN: u16 = 0x0d;
    pub const ADD: u16 = 0x6b;
    pub const L: u16 = 0x4c;
    pub const O: u16 = 0x4f;
}
const LIVE_CAPTIONS: &[u16] = &[vk::LWIN, vk::CONTROL, vk::L];

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    Quick,
    #[allow(dead_code)]
    Preferences,
    Launcher,
    Wifi,
    Bluetooth,
    Sound,
    // Retained for the existing optional detail page and its tests.
    #[allow(dead_code)]
    Accessibility,
    Display,
    FolderStack,
    Notifications,
    Tray,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SearchKind {
    #[default]
    All,
    Apps,
    Files,
}
impl SearchKind {
    fn indexes_files(self, query: &str) -> bool {
        self == Self::Files && query.trim().chars().count() >= 2
    }
    pub fn from_preference(value: u8) -> Self {
        match value {
            1 => Self::Apps,
            2 => Self::Files,
            _ => Self::All,
        }
    }
}

/// Transient, per-panel input state. Anything secret is wiped by
/// [`PanelInput::clear_sensitive`].
#[derive(Default)]
pub struct PanelInput {
    pub search: String,
    pub launcher_page: usize,
    pub launcher_folder: Option<usize>,
    pub launcher_drag: Option<usize>,
    pub launcher_scroll_at: Option<std::time::Instant>,
    pub(crate) catalogue_revision: u64,
    pub(crate) rank_cache: Option<LauncherRankCache>,
    pub search_kind: SearchKind,
    pub autofocus: bool,
    pub power_menu_open: bool,
    pub frequent: HashMap<String, u32>,
    pub wifi_choice: Option<WifiNetwork>,
    pub password: Zeroizing<String>,
    pub auto_connect: bool,
    pub confirm_remove: Option<String>,
    pub confirm_forget: bool,
    pub scroll_to_wifi_choice: bool,
    pub scroll_to_bluetooth_choice: bool,
}
impl PanelInput {
    pub fn clear_sensitive(&mut self) {
        self.rank_cache = None;
        self.password.zeroize();
        self.power_menu_open = false;
        self.wifi_choice = None;
        self.confirm_remove = None;
        self.confirm_forget = false;
        self.scroll_to_wifi_choice = false;
        self.scroll_to_bluetooth_choice = false;
    }
}

/// An intent produced by the UI for the caller to execute.
#[derive(Clone, Debug)]
pub enum Command {
    Volume(f32),
    Mute,
    Brightness(u8),
    Wifi(bool),
    Bluetooth(bool),
    ToggleNative(crate::platform::native_quick::Switch),
    View(Page),
    WifiScan,
    WifiConnect {
        network: WifiNetwork,
        password: Option<WifiPassword>,
        auto: bool,
    },
    WifiDisconnect(u128),
    WifiForget {
        interface: u128,
        profile: String,
    },
    BluetoothScan,
    BluetoothPair(String),
    BluetoothUnpair(String),
    Launch {
        target: PathBuf,
        args: String,
    },
    LauncherRefresh,
    LauncherLayout(Vec<crate::settings::LauncherTile>),
    IdentifyDisplays,
    RefreshDisplays,
    RetryUpdate,
    PowerMenu,
    PowerAction(crate::platform::power::PowerAction),
    SearchFiles {
        query: String,
        refresh: bool,
    },
    PinApp {
        name: String,
        target: PathBuf,
        args: String,
    },
    UnpinApp(PathBuf),
    ShowInFolder(PathBuf),
    RequestIcon(PathBuf),
    Uri(&'static str),
    Settings,
    Quick,
    Quit,
    Startup(bool),
    NotificationAccess,
    ExportProfile,
    ShowWelcome,
    ShowWhatsNew,
    BackupPreferences,
    RevokeSessionPermissions,
    FindRollback,
    RefreshCompatibility,
    RestoreBackup,
    RestoreManualBackup,
    RestoreRecoverySnapshot,
    KeepDesktopPreview,
    RevertDesktopPreview,
    UndoPreferenceChange,
    ClearPreferenceHistory,
    TogglePresentation,
    ClearLocalActivity,
    ToggleIntegrationPause,
    RepairPinnedShortcuts,
    ImportTaskbarPins,
    ClearIconCache,
    ImportProfile,
    OpenStack(PathBuf),
    ClearBadge(String),
    ClearAllBadges,
    DismissPanel,
    ActivateBadge(String),
    Apply(Settings),
    Refresh,
    CheckUpdates,
    InstallUpdate,
    CancelUpdate,
    Restore,
    Shortcut(&'static [u16]),
}

/// Read-only snapshot of system state for the control center.
pub struct State<'a> {
    // Preserve the full battery snapshot for optional control-center pages.
    #[allow(dead_code)]
    pub power: &'a PowerState,
    pub audio: &'a AudioState,
    pub net: &'a NetState,
    pub radios: &'a RadioSnapshot,
    pub native_switches: crate::platform::native_quick::Switches,
    pub brightness: Option<u8>,
    #[allow(dead_code)]
    pub health: Option<u8>,
    pub notice: Option<&'a str>,
    pub light: bool,
}

// ---------------------------------------------------------------------------
// Theme
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Palette {
    panel: Color32,
    tile: Color32,
    border: Color32,
    text: Color32,
    muted: Color32,
    accent: Color32,
    on_accent: Color32,
    danger: Color32,
}
impl Palette {
    fn new(light: bool) -> Self {
        if light {
            Self {
                panel: Color32::from_rgb(243, 246, 250),
                tile: Color32::WHITE,
                border: Color32::from_rgb(218, 219, 222),
                text: Color32::from_rgb(29, 30, 34),
                muted: Color32::from_rgb(95, 98, 106),
                accent: Color32::from_rgb(30, 102, 183),
                on_accent: Color32::WHITE,
                danger: Color32::from_rgb(196, 43, 28),
            }
        } else {
            Self {
                panel: Color32::from_rgb(21, 25, 32),
                tile: Color32::from_rgb(33, 39, 48),
                border: Color32::from_rgb(58, 60, 65),
                text: Color32::from_rgb(238, 239, 241),
                muted: Color32::from_rgb(165, 167, 174),
                accent: Color32::from_rgb(122, 178, 241),
                on_accent: Color32::from_rgb(18, 29, 45),
                danger: Color32::from_rgb(245, 107, 99),
            }
        }
    }

    fn for_settings(light: bool, modern: bool) -> Self {
        if !modern {
            let mut p = Self::new(light);
            if light {
                p.panel = Color32::from_rgb(246, 246, 246);
                p.tile = Color32::WHITE;
                p.border = Color32::from_rgb(219, 223, 230);
                p.text = Color32::BLACK;
                p.muted = Color32::from_rgb(82, 88, 100);
            } else {
                p.panel = Color32::from_rgb(30, 30, 32);
                p.tile = Color32::from_rgb(44, 44, 46);
                p.border = Color32::from_rgb(60, 65, 74);
                p.text = Color32::WHITE;
                p.muted = Color32::from_rgb(173, 181, 195);
            }
            return p;
        }
        if light {
            Self {
                panel: Color32::from_rgb(244, 245, 247),
                tile: Color32::WHITE,
                border: Color32::from_rgb(222, 225, 230),
                text: Color32::from_rgb(27, 30, 35),
                muted: Color32::from_rgb(82, 88, 98),
                accent: Color32::from_rgb(38, 96, 180),
                on_accent: Color32::WHITE,
                danger: Color32::from_rgb(184, 41, 56),
            }
        } else {
            Self {
                panel: Color32::from_rgb(22, 24, 28),
                tile: Color32::from_rgb(31, 34, 39),
                border: Color32::from_rgb(49, 53, 60),
                text: Color32::from_rgb(238, 240, 243),
                muted: Color32::from_rgb(173, 178, 186),
                accent: Color32::from_rgb(122, 169, 237),
                on_accent: Color32::from_rgb(20, 28, 40),
                danger: Color32::from_rgb(255, 137, 143),
            }
        }
    }

    /// The Control Center's colours when glass is behind this viewport.
    fn on_glass(self, ctx: &Context, light: bool) -> Self {
        let Some(fill) = surface_glass(ctx) else {
            return self;
        };
        let mut p = quick_palette(light);
        p.panel = fill;
        p
    }

    fn is_glass(self) -> bool {
        self.panel.a() < 250
    }

    /// Menus and tooltips cover other content, so they stay solid.
    fn popup(self) -> Color32 {
        if !self.is_glass() {
            self.panel
        } else if quick_light(self) {
            Color32::from_gray(246)
        } else {
            Color32::from_gray(44)
        }
    }

    /// Apply this palette to every widget drawn through `ui`.
    fn apply(self, ui: &mut Ui) {
        self.apply_visuals(ui.visuals_mut());
    }

    fn high_contrast(mut self, light: bool) -> Self {
        self.panel = if light {
            Color32::WHITE
        } else {
            Color32::BLACK
        };
        self.tile = self.panel;
        self.text = if light {
            Color32::BLACK
        } else {
            Color32::WHITE
        };
        self.muted = self.text;
        self.border = self.text;
        self.accent = if light {
            Color32::from_rgb(0, 55, 150)
        } else {
            Color32::from_rgb(255, 220, 0)
        };
        self.on_accent = if light {
            Color32::WHITE
        } else {
            Color32::BLACK
        };
        self
    }

    fn apply_visuals(self, v: &mut Visuals) {
        v.override_text_color = Some(self.text);
        v.selection.bg_fill = self.accent;
        v.selection.stroke = Stroke::new(1.0_f32, self.on_accent);
        v.slider_trailing_fill = true;
        for (state, fill) in [
            (&mut v.widgets.inactive, self.tile),
            (&mut v.widgets.hovered, self.border),
            (&mut v.widgets.active, self.accent),
        ] {
            state.bg_fill = fill;
            state.weak_bg_fill = fill;
            state.rounding = Rounding::same(9.0);
        }
        v.widgets.active.fg_stroke.color = self.on_accent;
        if self.is_glass() {
            // egui fades everything that is turned off halfway to this colour.
            v.widgets.noninteractive.weak_bg_fill =
                veil(if quick_light(self) { 40.0 } else { 90.0 });
        }
        v.window_fill = self.popup();
        v.extreme_bg_color = self.tile;
    }

    /// Use a complete, matching widget theme in the native settings window.
    fn apply_settings(self, ui: &mut Ui, light: bool) {
        *ui.visuals_mut() = self.settings_visuals(light);
        ui.spacing_mut().scroll = style::ScrollStyle::solid();
        ui.spacing_mut().item_spacing = vec2(8.0, 7.0);
        ui.spacing_mut().button_padding = vec2(12.0, 6.0);
        ui.spacing_mut().interact_size.y = 31.0;
    }

    fn settings_visuals(self, light: bool) -> Visuals {
        let mut v = if light {
            Visuals::light()
        } else {
            Visuals::dark()
        };
        self.apply_visuals(&mut v);
        let glass = self.is_glass();
        let track = if glass {
            quick_icon_background(self)
        } else if light {
            Color32::from_rgb(190, 194, 201)
        } else {
            Color32::from_rgb(74, 79, 88)
        };
        let hover = if glass {
            quick_active(self)
        } else if light {
            Color32::from_rgb(232, 235, 240)
        } else {
            Color32::from_rgb(43, 47, 55)
        };
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, self.text);
        v.widgets.noninteractive.bg_fill = track;
        if !glass {
            v.widgets.noninteractive.weak_bg_fill = track;
        }
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, self.border);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, self.text);
        v.widgets.inactive.bg_fill = track;
        v.widgets.inactive.weak_bg_fill = self.tile;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, self.border);
        v.widgets.hovered.fg_stroke = Stroke::new(1.5_f32, self.text);
        v.widgets.hovered.bg_fill = hover;
        v.widgets.hovered.weak_bg_fill = hover;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, track);
        v.widgets.active.fg_stroke = Stroke::new(1.5_f32, self.text);
        v.widgets.active.bg_fill = hover;
        v.widgets.active.weak_bg_fill = hover;
        v.widgets.active.bg_stroke = Stroke::new(1.0_f32, self.accent);
        v.widgets.open.fg_stroke = Stroke::new(1.0_f32, self.text);
        v.widgets.open.bg_fill = hover;
        v.widgets.open.weak_bg_fill = hover;
        v.widgets.open.bg_stroke = Stroke::new(1.0_f32, self.accent);
        v.extreme_bg_color = self.tile;
        v.faint_bg_color = hover;
        for state in [
            &mut v.widgets.noninteractive,
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
            &mut v.widgets.open,
        ] {
            state.rounding = Rounding::same(7.0);
        }
        v.selection.bg_fill = hover;
        v.selection.stroke = Stroke::new(1.0_f32, self.text);
        v.window_rounding = Rounding::same(12.0);
        v.panel_fill = self.panel;
        v.hyperlink_color = self.accent;
        v
    }

    fn paint_shell(self, painter: &Painter, rect: Rect) {
        painter.rect_filled(rect, PANEL_RADIUS, self.panel);
        painter.rect_stroke(rect, PANEL_RADIUS, Stroke::new(1.0_f32, self.border));
        let inner = rect.shrink(1.0);
        if inner.is_positive() {
            painter.rect_stroke(
                inner,
                PANEL_RADIUS - 1.0,
                Stroke::new(
                    0.6_f32,
                    if quick_light(self) {
                        Color32::from_white_alpha(130)
                    } else {
                        veil(18.0)
                    },
                ),
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Small drawing helpers
// ---------------------------------------------------------------------------

fn text(p: &Painter, at: Pos2, align: Align2, value: &str, size: f32, color: Color32) {
    p.text(at, align, value, FontId::proportional(size), color);
}

/// Shorten `value` to at most `n` characters, adding an ellipsis when cut.
#[cfg(test)]
fn truncate(value: &str, n: usize) -> String {
    let mut chars = value.chars();
    let mut s: String = chars.by_ref().take(n).collect();
    if chars.next().is_some() {
        s.push('…');
    }
    s
}

/// Paint a single line of text that is guaranteed to fit `rect`, ellipsizing
/// with a binary search over the character count.
fn fitted(p: &Painter, rect: Rect, value: &str, size: f32, color: Color32) {
    if !rect.is_positive() {
        return;
    }
    let painter = p.with_clip_rect(p.clip_rect().intersect(rect));
    let font = FontId::proportional(size);
    let chars: Vec<char> = value.chars().take(MAX_LABEL_CHARS).collect();
    let capped = value.chars().nth(MAX_LABEL_CHARS).is_some();
    let layout = |n: usize, ellipsis: bool| {
        let mut s: String = chars[..n].iter().collect();
        if ellipsis {
            s.push('…');
        }
        painter.layout_no_wrap(s, font.clone(), color)
    };
    let mut galley = layout(chars.len(), capped);
    if galley.size().x > rect.width() {
        // Largest prefix whose ellipsized layout still fits.
        let (mut lo, mut hi) = (0, chars.len());
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if layout(mid, true).size().x <= rect.width() {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        galley = layout(lo, true);
    }
    painter.galley(
        pos2(rect.left(), rect.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
}

/// A one-line label slot centred in `r`, `offset` pixels above or below centre.
fn line_rect(r: Rect, offset: f32) -> Rect {
    Rect::from_center_size(
        pos2(r.center().x, r.center().y + offset),
        vec2(r.width(), 18.0),
    )
}

/// Child `Ui` clipped to `rect`; nothing drawn in it can escape.
fn sub_ui(ui: &mut Ui, rect: Rect) -> Ui {
    let clip = ui.clip_rect().intersect(rect);
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::top_down(Align::Min)),
    );
    child.set_clip_rect(clip);
    child
}

/// Focus ring for custom-painted widgets, which egui does not outline itself.
fn focus_ring(painter: &Painter, rect: Rect, rounding: f32, p: Palette) {
    painter.rect_stroke(rect, rounding, Stroke::new(1.5_f32, p.accent));
}

/// A compact, GPU-painted glass material. No wallpaper capture, screen-sized
/// texture, or software blur. The existing native acrylic surface supplies
/// true background blur when supported; these layers also work without it.
/// Trilinear filtering: icons are minified, and plain bilinear sampling skips
/// source pixels, which showed up as jagged, shimmering edges.
pub(crate) const ICON_TEXTURE: TextureOptions = TextureOptions {
    magnification: eframe::egui::TextureFilter::Linear,
    minification: eframe::egui::TextureFilter::Linear,
    wrap_mode: eframe::egui::TextureWrapMode::ClampToEdge,
    mipmap_mode: Some(eframe::egui::TextureFilter::Linear),
};

/// Size trimmed, premultiplied artwork like every application icon.
pub(crate) fn fitted_icon(art: &::image::RgbaImage) -> ColorImage {
    let edge = crate::platform::icons::texture_edge();
    let image = crate::icon_art::fit(art, edge);
    ColorImage::from_rgba_premultiplied([edge as usize; 2], image.as_raw())
}

/// Align a resting icon with whole physical pixels.
pub(crate) fn snap_icon(p: &Painter, rect: Rect) -> Rect {
    let ppp = p.ctx().pixels_per_point();
    let round = |v: f32| (v * ppp).round() / ppp;
    Rect::from_min_size(
        pos2(round(rect.left()), round(rect.top())),
        vec2(round(rect.width()), round(rect.height())),
    )
}

/// The rounded tile behind glyph-only controls. It covers the same area as a
/// filled application icon.
fn glyph_tile(p: &Painter, rect: Rect, fg: Color32, alpha: f32) -> Rect {
    let tile = Rect::from_center_size(rect.center(), rect.size() * 0.90);
    let radius = tile.width() * 0.23;
    p.rect_filled(tile, radius, fg.gamma_multiply(0.13 * alpha));
    p.rect_stroke(
        tile.shrink(0.5),
        radius,
        Stroke::new(1.0_f32, fg.gamma_multiply(0.16 * alpha)),
    );
    tile
}

/// Two overlapping windows: Task View.
pub(crate) fn task_view_icon(p: &Painter, rect: Rect, fg: Color32, alpha: f32) {
    let tile = glyph_tile(p, rect, fg, alpha);
    let k = tile.width();
    let window = vec2(k * 0.40, k * 0.32);
    let back = Rect::from_center_size(tile.center() + vec2(k * 0.09, -k * 0.09), window);
    let front = Rect::from_center_size(tile.center() + vec2(-k * 0.09, k * 0.09), window);
    p.rect_filled(back, k * 0.06, fg.gamma_multiply(0.42 * alpha));
    p.rect_filled(front, k * 0.06, fg.gamma_multiply(0.95 * alpha));
}

/// A small board of tiles: Windows Widgets.
pub(crate) fn widgets_icon(p: &Painter, rect: Rect, fg: Color32, alpha: f32) {
    let tile = glyph_tile(p, rect, fg, alpha);
    let k = tile.width();
    let c = tile.center();
    for (x, y, w, h, strength) in [
        (-0.24, -0.24, 0.22, 0.48, 0.95),
        (0.02, -0.24, 0.22, 0.22, 0.60),
        (0.02, 0.02, 0.22, 0.22, 0.95),
    ] {
        p.rect_filled(
            Rect::from_min_size(c + vec2(x, y) * k, vec2(w, h) * k),
            k * 0.05,
            fg.gamma_multiply(strength * alpha),
        );
    }
}

/// Plain four-pane fallback when no logo artwork can be loaded.
pub(crate) fn windows_panes(p: &Painter, rect: Rect, color: Color32) {
    let k = rect.width() * 0.90;
    let pane = k * 0.475;
    for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        p.rect_filled(
            Rect::from_center_size(
                rect.center() + vec2(x, y) * (k - pane) * 0.5,
                Vec2::splat(pane),
            ),
            k * 0.02,
            color,
        );
    }
}

pub(crate) fn paced_fraction(
    ctx: &Context,
    id: Id,
    target: bool,
    enabled: bool,
    interval: std::time::Duration,
) -> f32 {
    let target = if target { 1.0_f32 } else { 0.0 };
    let dt = ctx.input(|input| input.stable_dt).clamp(0.001, 0.1);
    let prior = ctx.data_mut(|d| d.get_temp::<f32>(id)).unwrap_or(0.0);
    let mut next = if enabled {
        prior + (target - prior) * (1.0 - (-dt * 18.0).exp())
    } else {
        target
    };
    if (target - next).abs() < 0.015 {
        next = target;
    } else {
        ctx.request_repaint_after(interval);
    }
    ctx.data_mut(|d| d.insert_temp(id, next));
    next
}
pub(crate) fn glass_pointer_light(
    p: &Painter,
    r: Rect,
    radius: f32,
    vertical: bool,
    pointer: Pos2,
) {
    if !r.contains(pointer) {
        return;
    }
    let inset = (radius * 0.55).max(3.0);
    let (lo, hi, moving) = if vertical {
        (r.top() + inset, r.bottom() - inset, pointer.y)
    } else {
        (r.left() + inset, r.right() - inset, pointer.x)
    };
    if hi <= lo {
        return;
    }
    let position = moving.clamp(lo, hi);
    // A short graduated highlight, not a blur or a full-surface texture.
    for offset in -3_i32..=3 {
        let x = (position + offset as f32 * 10.0).clamp(lo, hi);
        let end = (x + 10.0).min(hi);
        if end <= x {
            continue;
        }
        let alpha = (1.0 - offset.abs() as f32 / 4.0) * 95.0;
        let points = if vertical {
            [pos2(r.left() + 2.5, x), pos2(r.left() + 2.5, end)]
        } else {
            [pos2(x, r.top() + 2.5), pos2(end, r.top() + 2.5)]
        };
        p.line_segment(
            points,
            Stroke::new(1.7_f32, Color32::from_white_alpha(alpha as u8)),
        );
    }
}
/// A white film of the given 8-bit strength. `Color32::from_white_alpha` works
/// in linear light, where small alphas come out several times brighter.
fn veil(alpha: f32) -> Color32 {
    Color32::WHITE.gamma_multiply((alpha / 255.0).clamp(0.0, 1.0))
}

pub(crate) fn glass_surface(
    p: &Painter,
    rect: Rect,
    radius: f32,
    light: bool,
    highlights: u8,
    depth: u8,
    vertical: bool,
) {
    if !rect.is_positive() {
        return;
    }
    let volume = f32::from(depth.min(100)) / 100.0;
    let r = rect.shrink(1.0);
    if !r.is_positive() {
        return;
    }
    let round = (radius - 1.0).max(0.0).min(r.width().min(r.height()) * 0.5);
    if volume > 0.0 {
        // A single convex mesh blends a bright edge into a darker lower edge.
        // Four short arcs keep the gradient entirely inside the rounded surface.
        let tint = |pt: Pos2| {
            let t = if vertical {
                (pt.x - r.left()) / r.width()
            } else {
                (pt.y - r.top()) / r.height()
            };
            let a = (1.0 - t.clamp(0.0, 1.0)).powi(2) * (if light { 60.0 } else { 48.0 }) * volume;
            if t < 0.62 {
                veil(a)
            } else {
                Color32::from_black_alpha(((t - 0.62) * 60.0 * volume) as u8)
            }
        };
        let mut mesh = eframe::egui::epaint::Mesh::default();
        mesh.colored_vertex(r.center(), tint(r.center()));
        let corners = [
            (
                pos2(r.right() - round, r.top() + round),
                -std::f32::consts::FRAC_PI_2,
            ),
            (pos2(r.right() - round, r.bottom() - round), 0.0),
            (
                pos2(r.left() + round, r.bottom() - round),
                std::f32::consts::FRAC_PI_2,
            ),
            (
                pos2(r.left() + round, r.top() + round),
                std::f32::consts::PI,
            ),
        ];
        for (center, start) in corners {
            for step in 0..=6 {
                let angle = start + std::f32::consts::FRAC_PI_2 * step as f32 / 6.0;
                let pt = center + vec2(angle.cos(), angle.sin()) * round;
                mesh.colored_vertex(pt, tint(pt));
            }
        }
        let count = mesh.vertices.len() as u32;
        for i in 1..count {
            mesh.add_triangle(0, i, if i + 1 == count { 1 } else { i + 1 });
        }
        p.add(Shape::mesh(mesh));
    }
    // One light hairline, the Control Center's 25% white at the default strength.
    p.rect_stroke(
        rect.shrink(0.5),
        (radius - 0.5).max(0.0),
        Stroke::new(1.0_f32, veil(f32::from(highlights.min(100)) * 0.85)),
    );
}

// ---------------------------------------------------------------------------
// Icons
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Icon {
    Wifi,
    Bluetooth,
    Sun,
    Volume,
    Mute,
    Airplane,
    Moon,
    Gear,
    Chevron,
    Power,
    Sliders,
    Refresh,
    LauncherRefresh,
    Window,
    Clipboard,
    Search,
    Grid,
    Lock,
    Restart,
    SignOut,
    Shield,
}

/// `steps + 1` points along an arc starting at `start` radians.
fn arc(center: Pos2, radius: f32, start: f32, sweep: f32, steps: usize) -> Vec<Pos2> {
    (0..=steps)
        .map(|i| {
            let a = start + sweep * i as f32 / steps as f32;
            center + vec2(a.cos(), a.sin()) * radius
        })
        .collect()
}

/// Eight radial ticks between radii `inner` and `outer`.
fn rays(p: &Painter, c: Pos2, inner: f32, outer: f32, stroke: Stroke) {
    for i in 0..8 {
        let a = i as f32 * TAU / 8.0;
        let d = vec2(a.cos(), a.sin());
        p.line_segment([c + d * inner, c + d * outer], stroke);
    }
}

fn launcher_refresh_glyph(p: &Painter, center: Pos2, color: Color32, rotation: f32) {
    let start = 0.35_f32 + rotation;
    let sweep = TAU - 1.08_f32;
    let end = start + sweep;
    let radius = 8.2_f32;
    let stroke = Stroke::new(2.0_f32, color);
    p.add(Shape::line(arc(center, radius, start, sweep, 32), stroke));
    let tip = center + vec2(end.cos(), end.sin()) * radius;
    let tangent = vec2(-end.sin(), end.cos());
    let normal = vec2(-tangent.y, tangent.x);
    let base = tip - tangent * 5.0;
    p.add(Shape::line(
        vec![base + normal * 3.0, tip, base - normal * 3.0],
        stroke,
    ));
}

fn glyph(p: &Painter, c: Pos2, icon: Icon, color: Color32) {
    let s = Stroke::new(1.7_f32, color);
    let line = |a: Vec2, b: Vec2| p.line_segment([c + a, c + b], s);
    let poly = |pts: &[Vec2]| pts.iter().map(|v| c + *v).collect::<Vec<_>>();
    match icon {
        Icon::Wifi => {
            let origin = c + vec2(0.0, 5.0);
            for r in [5.0, 9.0, 13.0] {
                p.add(Shape::line(arc(origin, r, -2.45, 1.76, 12), s));
            }
            p.circle_filled(origin, 1.6, color);
        }
        Icon::Bluetooth => {
            p.add(Shape::line(
                poly(&[
                    vec2(-6.0, -6.0),
                    vec2(5.0, 5.0),
                    vec2(0.0, 10.0),
                    vec2(0.0, -10.0),
                    vec2(5.0, -5.0),
                    vec2(-6.0, 6.0),
                ]),
                s,
            ));
        }
        Icon::Sun => {
            p.circle_stroke(c, 4.5, s);
            rays(p, c, 7.0, 10.5, s);
        }
        Icon::Volume | Icon::Mute => {
            p.add(Shape::convex_polygon(
                poly(&[
                    vec2(-10.0, -3.0),
                    vec2(-6.0, -3.0),
                    vec2(-1.0, -8.0),
                    vec2(-1.0, 8.0),
                    vec2(-6.0, 3.0),
                    vec2(-10.0, 3.0),
                ]),
                color,
                Stroke::NONE,
            ));
            if icon == Icon::Mute {
                line(vec2(3.0, -4.0), vec2(9.0, 4.0));
                line(vec2(9.0, -4.0), vec2(3.0, 4.0));
            } else {
                for r in [5.0, 9.0] {
                    p.add(Shape::line(arc(c, r, -0.85, 1.7, 8), s));
                }
            }
        }
        Icon::Airplane => {
            // A balanced, filled top-down aircraft silhouette.
            p.add(Shape::convex_polygon(
                poly(&[
                    vec2(0., -11.),
                    vec2(2.3, -6.),
                    vec2(2.3, 8.),
                    vec2(0., 10.5),
                    vec2(-2.3, 8.),
                    vec2(-2.3, -6.),
                ]),
                color,
                Stroke::NONE,
            ));
            for side in [-1., 1.] {
                p.add(Shape::convex_polygon(
                    poly(&[
                        vec2(0., -4.),
                        vec2(side * 10.5, 2.),
                        vec2(side * 10.5, 4.5),
                        vec2(0., 2.),
                    ]),
                    color,
                    Stroke::NONE,
                ));
                p.add(Shape::convex_polygon(
                    poly(&[
                        vec2(0., 5.),
                        vec2(side * 5., 8.),
                        vec2(side * 5., 10.),
                        vec2(0., 8.),
                    ]),
                    color,
                    Stroke::NONE,
                ));
            }
        }
        Icon::Moon => {
            // Fill the crescent as a strip of triangles rather than relying
            // on a platform font or drawing a concave polygon as convex.
            let outer = arc(c, 9.6, -1.18, -4.71, 24);
            let a = outer[0];
            let b = outer[24];
            let control = c + vec2(-8., 7.);
            let inner = |i: usize| {
                let t = i as f32 / 24.;
                let u = 1. - t;
                Pos2::ZERO
                    + a.to_vec2() * (u * u)
                    + control.to_vec2() * (2. * u * t)
                    + b.to_vec2() * (t * t)
            };
            let mut mesh = epaint::Mesh::default();
            for i in 0..=24 {
                mesh.colored_vertex(outer[i], color);
                mesh.colored_vertex(inner(i), color);
            }
            for i in 0..24u32 {
                let j = i * 2;
                if i != 23 {
                    mesh.add_triangle(j, j + 2, j + 3);
                }
                if i != 0 {
                    mesh.add_triangle(j, j + 3, j + 1);
                }
            }
            p.add(Shape::mesh(mesh));
            let mut outline = outer;
            outline.extend((1..24).rev().map(inner));
            outline.push(outline[0]);
            p.add(Shape::line(outline, Stroke::new(0.65_f32, color)));
        }
        Icon::Shield => {
            p.add(Shape::closed_line(
                vec![
                    c + vec2(-8.0, -7.0),
                    c + vec2(0.0, -10.0),
                    c + vec2(8.0, -7.0),
                    c + vec2(7.0, 2.0),
                    c + vec2(0.0, 9.0),
                    c + vec2(-7.0, 2.0),
                ],
                Stroke::new(1.8_f32, color),
            ));
            p.add(Shape::line(
                vec![
                    c + vec2(-4.0, 0.0),
                    c + vec2(-1.0, 3.0),
                    c + vec2(4.0, -3.0),
                ],
                Stroke::new(1.8_f32, color),
            ));
        }
        Icon::Gear => {
            p.circle_stroke(c, 6.3, s);
            p.circle_stroke(c, 2.5, s);
            rays(p, c, 6.0, 9.0, s);
        }
        Icon::Power => {
            p.add(Shape::line(arc(c, 8.0, -0.95, 5.04, 24), s));
            line(vec2(0.0, -10.0), vec2(0.0, -1.5));
        }
        Icon::Sliders => {
            for (y, x) in [(-7.0, -3.0), (0.0, 4.0), (7.0, -1.0)] {
                line(vec2(-10.0, y), vec2(x - 3.0, y));
                line(vec2(x + 3.0, y), vec2(10.0, y));
                p.circle_stroke(c + vec2(x, y), 2.6, s);
            }
        }
        Icon::Refresh => {
            p.add(Shape::line(arc(c, 8.0, -0.8, 4.8, 24), s));
            line(vec2(5.5, -5.7), vec2(5.5, -10.0));
            line(vec2(5.5, -5.7), vec2(10.0, -5.7));
        }
        Icon::LauncherRefresh => launcher_refresh_glyph(p, c, color, 0.0),
        Icon::Window => {
            p.rect_stroke(Rect::from_center_size(c, vec2(20.0, 16.0)), 2.0, s);
            line(vec2(-9.5, -3.0), vec2(9.5, -3.0));
            for x in [-6.5, -2.5, 1.5] {
                p.circle_filled(c + vec2(x, -5.5), 0.9, color);
            }
        }
        Icon::Clipboard => {
            p.rect_stroke(
                Rect::from_center_size(c + vec2(0.0, 1.0), vec2(15.0, 20.0)),
                2.0,
                s,
            );
            p.rect_filled(
                Rect::from_center_size(c + vec2(0.0, -9.0), vec2(8.0, 4.5)),
                2.0,
                color,
            );
            for y in [-3.0, 1.0, 5.0] {
                line(vec2(-4.0, y), vec2(4.0, y));
            }
        }
        Icon::Search => {
            p.circle_stroke(c + vec2(-2.0, -2.0), 6.2, s);
            line(vec2(2.5, 2.5), vec2(9.0, 9.0));
        }
        Icon::Grid => {
            for y in [-4.5, 4.5] {
                for x in [-4.5, 4.5] {
                    p.rect_stroke(
                        Rect::from_center_size(c + vec2(x, y), vec2(7.0, 7.0)),
                        1.0,
                        s,
                    );
                }
            }
        }
        Icon::Lock => {
            p.add(Shape::line(
                arc(
                    c + vec2(0.0, -3.0),
                    4.7,
                    -std::f32::consts::PI,
                    std::f32::consts::PI,
                    16,
                ),
                s,
            ));
            line(vec2(-4.7, -3.0), vec2(-4.7, -1.0));
            line(vec2(4.7, -3.0), vec2(4.7, -1.0));
            p.rect_stroke(
                Rect::from_center_size(c + vec2(0.0, 4.0), vec2(14.0, 11.0)),
                2.0,
                s,
            );
        }
        Icon::Restart => {
            p.add(Shape::line(arc(c, 8.0, -2.5, 5.45, 24), s));
            line(vec2(-6.4, -4.8), vec2(-6.4, -10.0));
            line(vec2(-6.4, -4.8), vec2(-1.0, -4.8));
        }
        Icon::SignOut => {
            p.add(Shape::line(
                poly(&[
                    vec2(1.0, -8.0),
                    vec2(-8.0, -8.0),
                    vec2(-8.0, 8.0),
                    vec2(1.0, 8.0),
                ]),
                s,
            ));
            line(vec2(-2.0, 0.0), vec2(9.0, 0.0));
            line(vec2(5.0, -4.0), vec2(9.0, 0.0));
            line(vec2(5.0, 4.0), vec2(9.0, 0.0));
        }
        Icon::Chevron => {
            line(vec2(-3.0, -5.0), vec2(3.0, 0.0));
            line(vec2(3.0, 0.0), vec2(-3.0, 5.0));
        }
    }
}

// ---------------------------------------------------------------------------
// Battery
// ---------------------------------------------------------------------------

/// Return a factual `(headline, detail)` battery status.
/// "Unknown" and "absent" are deliberately distinct states.
pub fn battery_label(b: &PowerState) -> (String, String) {
    if b.battery_present == Some(false) {
        return ("AC power".into(), "No battery detected".into());
    }
    let headline = b
        .percent
        .map(|n| format!("{n}%"))
        .unwrap_or_else(|| "Battery status".into());
    let detail = if b.ac_online && b.percent == Some(100) {
        "Fully charged".into()
    } else if b.charging {
        "Charging".into()
    } else if b.ac_online && b.charging_known {
        "Plugged in · not charging".into()
    } else if b.ac_online {
        "Plugged in · charge state unknown".into()
    } else if let Some(t) = b.secs_remaining {
        format!("{}h {:02}m remaining", t / 3600, (t % 3600) / 60)
    } else if b.battery_present == Some(true) && b.ac_known {
        "On battery".into()
    } else {
        "Waiting for Windows power data".into()
    };
    (headline, detail)
}

// ---------------------------------------------------------------------------
// Control center
// ---------------------------------------------------------------------------

/// A toggle row with an optional separate detail action. The connectivity
/// group shares a background: no nested cards, borders or decorative badges.
struct Tile<'a> {
    id: &'a str,
    icon: Icon,
    name: &'a str,
    subtitle: &'a str,
    active: bool,
    enabled: bool,
    main: Command,
    details: Option<Command>,
}

const TILE_DETAIL_W: f32 = 29.0;
/// Distance from the top of a tile to the middle of its icon and labels.
const TILE_LINE: f32 = 25.5;
pub(crate) const QUICK_RADIUS: f32 = 20.0;
const MODULE_RADIUS: f32 = 12.5;
/// Size of every label in the Control Center except its heading.
const QUICK_TEXT: f32 = 12.5;

fn quick_light(p: Palette) -> bool {
    p.text.r() < 128
}

fn quick_hover(p: Palette) -> Color32 {
    if quick_light(p) {
        Color32::from_black_alpha(11)
    } else {
        veil(16.0)
    }
}

fn quick_icon_background(p: Palette) -> Color32 {
    if quick_light(p) {
        Color32::from_black_alpha(17)
    } else {
        veil(34.0)
    }
}

fn quick_module(painter: &Painter, rect: Rect, p: Palette) {
    painter.rect_filled(rect, MODULE_RADIUS, p.tile);
}

/// Card colour of a switch that is on.
fn quick_active(p: Palette) -> Color32 {
    if quick_light(p) {
        Color32::from_rgb(80, 80, 80).gamma_multiply(0.24)
    } else {
        Color32::from_rgb(217, 217, 217).gamma_multiply(0.24)
    }
}

fn tile(ui: &mut Ui, rect: Rect, p: Palette, t: Tile<'_>, out: &mut Vec<Command>) {
    let Tile {
        id,
        icon,
        name,
        subtitle,
        active,
        enabled,
        main,
        details,
    } = t;
    let main_rect = if details.is_some() {
        Rect::from_min_max(rect.min, pos2(rect.right() - TILE_DETAIL_W, rect.bottom()))
    } else {
        rect
    };
    let response = ui.interact(
        main_rect,
        Id::new(("control-tile", id)),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    response.widget_info(|| {
        WidgetInfo::labeled(WidgetType::Button, enabled, format!("{name}, {subtitle}"))
    });
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        MODULE_RADIUS,
        if active { quick_active(p) } else { p.tile },
    );
    if enabled && response.hovered() {
        painter.rect_filled(rect, MODULE_RADIUS, quick_hover(p));
    }
    if response.has_focus() && enabled {
        focus_ring(painter, rect.shrink(1.), MODULE_RADIUS - 1., p);
    }
    let color = if enabled { p.text } else { p.muted };
    glyph(
        painter,
        pos2(rect.left() + 19., rect.top() + TILE_LINE),
        icon,
        color,
    );
    let labels = Rect::from_min_max(
        pos2(rect.left() + 36., rect.top()),
        pos2(main_rect.right() - 1., rect.top() + 2. * TILE_LINE),
    );
    fitted(painter, line_rect(labels, -7.5), name, QUICK_TEXT, color);
    fitted(painter, line_rect(labels, 7.5), subtitle, QUICK_TEXT, color);
    if enabled && response.clicked() {
        out.push(main);
    }
    if enabled {
        response
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(format!("{name} · {subtitle}"));
    } else {
        response.on_hover_text(format!("{name} · {subtitle}"));
    }

    if let Some(cmd) = details {
        let detail_label = if matches!(&cmd, Command::Uri(target) if *target == uri::AIRPLANE) {
            "Open Windows Airplane mode settings".to_owned()
        } else {
            format!("{name} details")
        };
        let hit = Rect::from_min_max(pos2(rect.right() - TILE_DETAIL_W, rect.top()), rect.max);
        let response = ui.interact(hit, Id::new(("control-detail", id)), Sense::click());
        response
            .widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, detail_label.clone()));
        let button =
            Rect::from_center_size(pos2(hit.center().x, rect.top() + TILE_LINE), vec2(23., 27.));
        if response.hovered() {
            ui.painter().rect_filled(button, 7., quick_hover(p));
        }
        if response.has_focus() {
            focus_ring(ui.painter(), button, 7., p);
        }
        glyph(
            ui.painter(),
            button.center(),
            Icon::Chevron,
            if response.hovered() { p.text } else { p.muted },
        );
        if response.clicked() {
            out.push(cmd);
        }
        response
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(detail_label);
    }
}

/// Flat icon button used only in Control Center. A background appears on
/// hover/focus, not around every icon. Disabled controls are non-interactive.
fn quick_icon_button(
    ui: &mut Ui,
    rect: Rect,
    p: Palette,
    id: &str,
    icon: Icon,
    enabled: bool,
    tip: &str,
) -> bool {
    let response = ui.interact(
        rect,
        Id::new(("quick-icon", id)),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, tip));
    let painter = ui.painter();
    if enabled && response.hovered() {
        painter.circle_filled(
            rect.center(),
            rect.height().min(rect.width()) / 2.,
            quick_hover(p),
        );
    }
    if enabled && response.has_focus() {
        focus_ring(painter, rect, 8., p);
    }
    glyph(
        painter,
        rect.center(),
        icon,
        if enabled { p.text } else { p.muted },
    );
    let clicked = enabled && response.clicked();
    if enabled {
        response
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(tip);
    } else {
        response.on_hover_text(tip);
    }
    clicked
}

// ---------------------------------------------------------------------------
// Now playing
// ---------------------------------------------------------------------------

const MEDIA_GAP: f32 = 8.0;
const MEDIA_PLAY_SLOT: f32 = 52.0;
const MEDIA_ART_SLOT: f32 = 144.0;
const MEDIA_MAX_SLOT: f32 = 440.0;

/// Measure the same fonts used to draw the player, in logical points.
/// Cached by DockApp on track/artist/source or DPI changes, not every frame.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct MediaTextWidths {
    pub dock_title: f32,
    pub dock_artist: f32,
    pub topbar: f32,
}

pub(crate) fn measure_media_text(
    ctx: &Context,
    media: &crate::platform::media::NowPlaying,
) -> MediaTextWidths {
    let title = media
        .title
        .lines()
        .next()
        .filter(|line| !line.trim().is_empty())
        .unwrap_or("Now playing");
    let mut title_chars = title.chars().take(MAX_LABEL_CHARS + 1);
    let mut title: String = title_chars.by_ref().take(MAX_LABEL_CHARS).collect();
    if title_chars.next().is_some() {
        title.push('…');
    }
    let artist =
        crate::platform::media::fit_artist_source(&media.artist, &media.source_name, |s| {
            s.chars().count() <= MAX_LABEL_CHARS
        });
    let top_artist =
        crate::platform::media::fit_artist_source(&media.artist, &media.source_name, |s| {
            s.encode_utf16().count() <= 62
        });
    // Layout only: this painter never submits a visible shape.
    let painter = Painter::new(
        ctx.clone(),
        LayerId::new(Order::Background, Id::new("media-text-measure")),
        Rect::from_min_size(Pos2::ZERO, vec2(1.0, 1.0)),
    );
    let measure = |label: &str, size: f32| {
        painter
            .layout_no_wrap(label.to_owned(), FontId::proportional(size), Color32::WHITE)
            .size()
            .x
    };
    MediaTextWidths {
        dock_title: measure(&title, 13.0),
        dock_artist: measure(&artist, 10.5),
        // Native and compatibility TopBar render title/artist at 12/10 DIP.
        topbar: measure(&title, 12.0).max(measure(&top_artist, 10.0)),
    }
}

/// Preserve existing app slots before expanding metadata. If the dock is
/// already crowded, reserve at most a play-only slot and keep overflow
/// scrolling instead of letting a long song title displace more applications.
pub(crate) fn media_room_for_icons(room: f32, app_slot: f32, count: usize) -> f32 {
    if count == 0 {
        return room.max(0.0);
    }
    let slot = app_slot.max(0.0);
    let remaining = room - count as f32 * slot;
    if remaining >= MEDIA_PLAY_SLOT {
        remaining
    } else {
        (room - slot).clamp(0.0, MEDIA_PLAY_SLOT)
    }
}

/// The reservation includes eight points of separation from the app icons.
/// Calculate the width of the actual artwork, buttons and measured text, then
/// cap it by the available room. Use stable 8-point buckets to avoid tiny
/// window resizes when metadata differs by only a few pixels.
pub(crate) fn media_slot_width(room: f32, text_width: f32, height: f32) -> f32 {
    if !room.is_finite() || !height.is_finite() || height < 26.0 || room < MEDIA_PLAY_SLOT {
        return 0.0;
    }
    let room = room.floor();
    let button = (height - 4.0).clamp(22.0, 29.0);
    let artwork = (height - 8.0).min(36.0);
    // Metadata bounds in MediaLayout: left = 4 + artwork + 7,
    // right = width - 3 * button - 12. Include the outer dock gap.
    let chrome = MEDIA_GAP + artwork + 3.0 * button + 23.0;
    let minimum = (220.0 + MEDIA_GAP).max(chrome + 40.0);
    if room >= minimum {
        let text_width = if text_width.is_finite() {
            text_width.max(0.0)
        } else {
            0.0
        };
        let desired = ((chrome + text_width + 6.0).max(minimum) / 8.0).ceil() * 8.0;
        desired.min(MEDIA_MAX_SLOT).min(room)
    } else if room >= MEDIA_ART_SLOT {
        MEDIA_ART_SLOT
    } else {
        MEDIA_PLAY_SLOT
    }
}

struct MediaLayout {
    artwork: Option<Rect>,
    title: Option<Rect>,
    artist: Option<Rect>,
    previous: Option<Rect>,
    play_pause: Rect,
    next: Option<Rect>,
}
impl MediaLayout {
    fn new(rect: Rect) -> Option<Self> {
        let mut layout = Self::with_artwork(rect, 0.0)?;
        layout.artwork = None;
        layout.title = layout.title.map(|mut r| {
            r.min.x = rect.left() + 12.0;
            r
        });
        layout.artist = layout.artist.map(|mut r| {
            r.min.x = rect.left() + 12.0;
            r
        });
        Some(layout)
    }
    fn reserve_pip(&mut self, rect: Rect) -> Option<Rect> {
        let title = self.title.filter(|r| r.width() >= 40.0)?;
        let area =
            Rect::from_center_size(pos2(title.left() + 10.0, rect.center().y), vec2(20.0, 20.0));
        self.title.as_mut().unwrap().min.x += 26.0;
        if let Some(artist) = self.artist.as_mut() {
            artist.min.x += 26.0;
        }
        Some(area)
    }
    fn open_area(&self) -> Option<Rect> {
        self.details_area().map_or(self.artwork, |details| {
            Some(
                self.artwork
                    .map_or(details, |artwork| artwork.union(details)),
            )
        })
    }
    fn details_area(&self) -> Option<Rect> {
        [self.title, self.artist]
            .into_iter()
            .flatten()
            .reduce(|a, b| a.union(b))
    }
    fn with_artwork(rect: Rect, artwork_limit: f32) -> Option<Self> {
        if rect.width() < 42.0 || rect.height() < 26.0 {
            return None;
        }
        let cy = rect.center().y;
        let button = (rect.height() - 4.0).clamp(22.0, 29.0);
        let play_only = rect.width() < 120.0;
        if play_only {
            return Some(Self {
                artwork: None,
                title: None,
                artist: None,
                previous: None,
                play_pause: Rect::from_center_size(rect.center(), vec2(button, button)),
                next: None,
            });
        }
        let next = Rect::from_center_size(
            pos2(rect.right() - 3.0 - button / 2.0, cy),
            vec2(button, button),
        );
        let play_pause = next.translate(vec2(-button - 2.0, 0.0));
        let previous = play_pause.translate(vec2(-button - 2.0, 0.0));
        let size = (rect.height() - 8.0)
            .min(artwork_limit)
            .min((previous.left() - rect.left() - 8.0).max(1.0));
        let artwork =
            Rect::from_center_size(pos2(rect.left() + 4.0 + size / 2.0, cy), vec2(size, size));
        let left = artwork.right() + 7.0;
        let right = previous.left() - 5.0;
        let metadata = rect.width() >= 220.0 && right - left >= 40.0;
        let lines = metadata && rect.height() >= 36.0;
        let title = metadata.then(|| {
            Rect::from_min_max(
                pos2(left, cy - if lines { 14.0 } else { 8.0 }),
                pos2(right, cy + if lines { 1.0 } else { 8.0 }),
            )
        });
        let artist =
            lines.then(|| Rect::from_min_max(pos2(left, cy + 2.0), pos2(right, cy + 15.0)));
        Some(Self {
            artwork: Some(artwork),
            title,
            artist,
            previous: Some(previous),
            play_pause,
            next: Some(next),
        })
    }
}

fn media_glyph(
    painter: &Painter,
    center: Pos2,
    action: crate::platform::media::Action,
    color: Color32,
) {
    use crate::platform::media::Action;
    let triangle = |points: [Vec2; 3]| {
        painter.add(Shape::convex_polygon(
            points.into_iter().map(|v| center + v).collect(),
            color,
            Stroke::NONE,
        ));
    };
    match action {
        Action::Previous => {
            triangle([vec2(7., -8.), vec2(7., 8.), vec2(-6., 0.)]);
            painter.rect_filled(
                Rect::from_center_size(center + vec2(-9., 0.), vec2(3., 16.)),
                1.,
                color,
            );
        }
        Action::Next => {
            triangle([vec2(-7., -8.), vec2(-7., 8.), vec2(6., 0.)]);
            painter.rect_filled(
                Rect::from_center_size(center + vec2(9., 0.), vec2(3., 16.)),
                1.,
                color,
            );
        }
        Action::Play | Action::Toggle => triangle([vec2(-6., -10.), vec2(-6., 10.), vec2(10., 0.)]),
        Action::Pause => {
            for x in [-4.5, 4.5] {
                painter.rect_filled(
                    Rect::from_center_size(center + vec2(x, 0.), vec2(5., 18.)),
                    1.5,
                    color,
                );
            }
        }
    }
}

fn transport_button(
    ui: &mut Ui,
    rect: Rect,
    palette: Palette,
    action: crate::platform::media::Action,
    enabled: bool,
    primary: bool,
    tip: &str,
) -> bool {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let key = match action {
        crate::platform::media::Action::Previous => "previous",
        crate::platform::media::Action::Next => "next",
        _ => "play-pause",
    };
    let response = ui.interact(rect, Id::new(("media-transport", key)), sense);
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, tip));
    let painter = ui.painter();
    let hot = enabled && response.hovered();
    let (fill, foreground) = if !enabled {
        (Color32::TRANSPARENT, palette.muted.gamma_multiply(0.45))
    } else if primary {
        (
            if hot {
                palette.border
            } else {
                Color32::TRANSPARENT
            },
            palette.text,
        )
    } else {
        (
            if hot {
                palette.border
            } else {
                Color32::TRANSPARENT
            },
            palette.text,
        )
    };
    let corner = if primary {
        rect.width().min(rect.height()) * 0.5
    } else {
        7.0
    };
    if fill != Color32::TRANSPARENT {
        painter.rect_filled(rect, corner, fill);
    }
    if response.has_focus() && enabled {
        focus_ring(painter, rect.expand(2.), corner + 2., palette);
    }
    media_glyph(painter, rect.center(), action, foreground);
    let clicked = enabled && response.clicked();
    if enabled {
        response
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(tip);
    } else {
        response.on_hover_text(format!("{tip} is unavailable for this player"));
    }
    clicked
}

/// Report whether this dock slot actually paints a cover (play-only slots do not).
pub(crate) fn media_strip_has_cover(rect: Rect) -> bool {
    MediaLayout::new(rect).is_some_and(|layout| layout.artwork.is_some())
}

/// A dock-only artwork activation is intentionally distinct from SMTC
/// transport commands; the application resolves the source identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaStripAction {
    OpenSource,
    PictureInPicture,
    Transport(crate::platform::media::Action),
}

/// Inline player: live artwork, fitted track details, and real media
/// commands. A compact slot still exposes the current track on hover.
pub fn media_strip(
    ui: &mut Ui,
    rect: Rect,
    light: bool,
    media: &crate::platform::media::NowPlaying,
    artwork: Option<&TextureHandle>,
) -> Option<MediaStripAction> {
    paint_media_strip(ui, rect, light, media, artwork, false)
}

fn paint_media_strip(
    ui: &mut Ui,
    rect: Rect,
    light: bool,
    media: &crate::platform::media::NowPlaying,
    artwork: Option<&TextureHandle>,
    popup: bool,
) -> Option<MediaStripAction> {
    use crate::platform::media::Action;
    let mut layout = if popup {
        MediaLayout::with_artwork(rect.shrink2(vec2(6., 4.)), 48.)?
    } else {
        MediaLayout::new(rect)?
    };
    let pip_area = if !popup && media.pip_browser().is_some() {
        layout.reserve_pip(rect)
    } else {
        None
    };
    let palette = if popup {
        quick_palette(light)
    } else {
        Palette::new(light)
    };
    let mut child = sub_ui(ui, rect);
    let painter = child.painter();
    if popup {
        quick_module(painter, rect, palette);
    } else {
        let radius = (rect.height() * 0.5).min(10.0);
        painter.rect_filled(rect, radius, glass_tile(light));
    }

    let title = media
        .title
        .lines()
        .next()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Now playing");
    let artist = media
        .artist
        .lines()
        .next()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(media.source_name.as_str());
    if let Some(area) = layout.artwork {
        // In the dock the cover or logo stands alone, without a tile behind it.
        if popup {
            painter.rect_filled(area, 7.0, palette.tile);
        }
        if let Some(texture) = artwork {
            let [w, h] = texture.size();
            let scale = (area.width() / w.max(1) as f32).min(area.height() / h.max(1) as f32);
            let image =
                Rect::from_center_size(area.center(), vec2(w as f32 * scale, h as f32 * scale));
            painter.image(
                texture.id(),
                image,
                Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        } else {
            let c = area.center();
            let k = area.width().min(area.height()) / 36.0;
            painter.circle_filled(c + vec2(-3., 6.) * k, 4.0 * k, palette.muted);
            painter.line_segment(
                [c + vec2(0., 6.) * k, c + vec2(0., -8.) * k],
                Stroke::new(2.3 * k, palette.muted),
            );
            painter.line_segment(
                [c + vec2(0., -8.) * k, c + vec2(8., -5.) * k],
                Stroke::new(2.3 * k, palette.muted),
            );
        }
    }
    if let Some(r) = layout.title {
        fitted(painter, r, title, 13.0, palette.text);
    }
    if let Some(r) = layout.artist {
        if popup {
            fitted(painter, r, artist, 10.5, palette.muted);
        } else {
            let font = FontId::proportional(10.5);
            let attribution = crate::platform::media::fit_artist_source(
                &media.artist,
                &media.source_name,
                |label| {
                    label.chars().count() <= MAX_LABEL_CHARS
                        && painter
                            .layout_no_wrap(label.to_owned(), font.clone(), palette.muted)
                            .size()
                            .x
                            <= r.width()
                },
            );
            fitted(painter, r, &attribution, 10.5, palette.muted);
        }
    }

    // The artwork, title and artist/source line form one precise open-app
    // area inside the player's child UI, excluding all playback controls.
    // The popup keeps its previous behavior; the dock's right-click is
    // handled by DockApp and must never activate the media application.
    // For a video the picture has its own action, so only the text opens the app.
    let picture_in_picture = pip_area.is_some_and(|area| {
        painter.rect_stroke(area.shrink(3.0), 2.0, Stroke::new(1.0, palette.text));
        painter.rect_filled(
            Rect::from_min_size(area.center(), vec2(5.0, 4.0)),
            1.0,
            palette.text,
        );
        let response = child.interact(area, Id::new("dock-media-pip"), Sense::click());
        response
            .widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, "Picture-in-picture"));
        if response.hovered() {
            child.painter().rect_stroke(
                area.expand(1.0),
                7.0,
                Stroke::new(1.5, palette.text.gamma_multiply(0.55)),
            );
        }
        let clicked = response.clicked();
        response.on_hover_cursor(CursorIcon::PointingHand);
        clicked
    });
    let open_area = if pip_area.is_some() {
        layout.details_area()
    } else {
        layout.open_area()
    };
    let open_source = !popup
        && open_area.is_some_and(|area| {
            let enabled = !media.source_id.is_empty();
            let response = child.interact(
                area,
                Id::new("dock-media-open-source"),
                if enabled {
                    Sense::click()
                } else {
                    Sense::hover()
                },
            );
            response.widget_info(|| {
                WidgetInfo::labeled(WidgetType::Button, enabled, "Open media application")
            });
            let clicked = enabled && response.clicked();
            if enabled {
                response.on_hover_cursor(CursorIcon::PointingHand);
            }
            clicked
        });

    let previous = layout.previous.is_some_and(|r| {
        transport_button(
            &mut child,
            r,
            palette,
            Action::Previous,
            media.can_previous,
            false,
            "Previous track",
        )
    });
    let toggle = if media.playing {
        Action::Pause
    } else {
        Action::Play
    };
    let label = format!(
        "{} · {}",
        if media.playing { "Pause" } else { "Play" },
        title
    );
    let play_pause = transport_button(
        &mut child,
        layout.play_pause,
        palette,
        toggle,
        media.can_play_pause,
        true,
        &label,
    );
    let next = layout.next.is_some_and(|r| {
        transport_button(
            &mut child,
            r,
            palette,
            Action::Next,
            media.can_next,
            false,
            "Next track",
        )
    });
    if picture_in_picture {
        Some(MediaStripAction::PictureInPicture)
    } else if open_source {
        Some(MediaStripAction::OpenSource)
    } else if previous {
        Some(MediaStripAction::Transport(Action::Previous))
    } else if play_pause {
        Some(MediaStripAction::Transport(toggle))
    } else if next {
        Some(MediaStripAction::Transport(Action::Next))
    } else {
        None
    }
}

/// Shared geometry for paint and hit targets. On unusually narrow displays,
/// switch to one column and scroll; never squish labels or overlap modules.
struct QuickLayout {
    x: f32,
    w: f32,
    y: f32,
    stacked: bool,
    airplane: bool,
    night: bool,
    display: bool,
    sound: bool,
}
impl QuickLayout {
    // The design is 590 units wide; these are its distances at QUICK_WIDTH.
    const LEFT: f32 = 28.;
    const RIGHT: f32 = 23.;
    const TOP: f32 = 76.;
    const BOTTOM: f32 = 41.;
    const CARD: f32 = 65.;
    const COLUMN_GAP: f32 = 12.;
    const ROW_GAP: f32 = 16.;
    const SECTION_GAP: f32 = 29.;
    const SLIDER_GAP: f32 = 21.;
    #[cfg(test)]
    fn height_for_width(width: f32) -> f32 {
        Self::with_settings(
            Rect::from_min_size(Pos2::ZERO, vec2(width, QUICK_HEIGHT)),
            &Settings::default(),
        )
        .height()
    }
    #[cfg(test)]
    fn new(rect: Rect) -> Self {
        Self::with_settings(rect, &Settings::default())
    }
    fn with_settings(rect: Rect, settings: &Settings) -> Self {
        Self {
            x: rect.left() + Self::LEFT,
            w: (rect.width() - Self::LEFT - Self::RIGHT).max(1.),
            y: rect.top(),
            stacked: rect.width() < 330.,
            airplane: settings.cc_airplane,
            night: settings.cc_night_light,
            display: settings.cc_display,
            sound: settings.cc_sound,
        }
    }
    fn quick_actions(&self) -> usize {
        self.airplane as usize + self.night as usize
    }
    fn tiles_bottom(&self) -> f32 {
        let rows = 2 + if self.stacked {
            self.quick_actions()
        } else {
            0
        };
        Self::TOP + rows as f32 * (Self::CARD + Self::ROW_GAP) - Self::ROW_GAP
    }
    fn slider_top(&self) -> f32 {
        self.tiles_bottom() + Self::SECTION_GAP
    }
    fn cards_bottom(&self) -> f32 {
        match self.display as usize + self.sound as usize {
            0 => self.tiles_bottom(),
            n => self.slider_top() + n as f32 * (Self::CARD + Self::SLIDER_GAP) - Self::SLIDER_GAP,
        }
    }
    fn height(&self) -> f32 {
        self.cards_bottom() + Self::BOTTOM
    }
    fn header(&self) -> Rect {
        Rect::from_min_size(pos2(self.x, self.y + 22.), vec2(self.w, 28.))
    }
    /// `column` 0 holds Wi-Fi and Bluetooth, 1 the two Windows switches.
    fn tile_rect(&self, index: usize, column: usize) -> Rect {
        let half = (self.w - Self::COLUMN_GAP) * 0.5;
        let (x, w, row) = if self.stacked {
            (self.x, self.w, column * 2 + index)
        } else if self.quick_actions() == 0 {
            (self.x, self.w, index)
        } else {
            (
                self.x + column as f32 * (half + Self::COLUMN_GAP),
                half,
                index,
            )
        };
        let top = Self::TOP + row as f32 * (Self::CARD + Self::ROW_GAP);
        Rect::from_min_size(pos2(x, self.y + top), vec2(w, Self::CARD))
    }
    fn slider_card(&self, row: usize) -> Rect {
        let slot = if row == 1 && !self.display { 0 } else { row };
        let top = self.slider_top() + slot as f32 * (Self::CARD + Self::SLIDER_GAP);
        Rect::from_min_size(pos2(self.x, self.y + top), vec2(self.w, Self::CARD))
    }
    /// Hit area of a slider: its bar, plus room for the knob and the pointer.
    fn slider_rect(&self, row: usize) -> Rect {
        let card = self.slider_card(row);
        Rect::from_min_max(
            pos2(card.left() + 16. - KNOB_OVERHANG, card.top() + 29.),
            pos2(card.right() - 16. + KNOB_OVERHANG, card.top() + 56.),
        )
    }
    fn leading_button(&self, row: usize) -> Rect {
        let card = self.slider_card(row);
        Rect::from_center_size(pos2(card.left() + 26., card.top() + 15.5), vec2(26., 26.))
    }
    fn trailing_button(&self, row: usize) -> Rect {
        let card = self.slider_card(row);
        Rect::from_center_size(pos2(card.right() - 7., card.top() + 15.5), vec2(14., 24.))
    }
    fn media_rect(&self, bounds: Rect) -> Rect {
        let top = bounds.top() + self.cards_bottom() + Self::SLIDER_GAP;
        Rect::from_min_size(
            pos2(self.x, top),
            vec2(self.w, QUICK_MEDIA_HEIGHT - Self::SLIDER_GAP),
        )
    }
}

fn quick_palette(light: bool) -> Palette {
    let mut p = Palette::new(light);
    // Slate glass from the Control Center design, with a white-tinted twin for
    // light mode. Near-opaque here; `quick_with_preferences` thins it when a
    // real blur is underneath.
    if light {
        p.panel = Color32::from_rgb(242, 242, 242).gamma_multiply(0.98);
        p.tile = veil(118.0);
        p.border = veil(165.0);
        p.text = Color32::from_rgb(32, 32, 32);
        p.muted = Color32::from_gray(58);
        p.accent = Color32::from_gray(64);
        p.on_accent = Color32::WHITE;
        p.danger = Color32::from_rgb(150, 20, 15);
    } else {
        p.panel = Color32::from_rgb(28, 28, 28).gamma_multiply(0.98);
        p.tile = Color32::from_gray(217).gamma_multiply(0.18);
        p.border = veil(64.0);
        p.text = Color32::WHITE;
        p.muted = Color32::from_gray(232);
        p.accent = Color32::from_gray(217);
        // The accent is light here, so what sits on it has to be dark.
        p.on_accent = Color32::from_gray(28);
        p.danger = Color32::from_rgb(255, 196, 190);
    }
    p
}

/// The Control Center's card colour, for the grouped areas of the glass dock.
pub(crate) fn glass_tile(light: bool) -> Color32 {
    quick_palette(light).tile
}

/// Running and focused marks on the dock, neutral like the rest of the glass.
pub(crate) fn dock_mark(light: bool) -> Color32 {
    quick_palette(light).accent
}

/// Keep tint in one layer: `glass_fill` over an untinted blur.
pub(crate) const QUICK_TINT: u8 = 0;

/// The one fill behind every panel and window, following the dock's own opacity
/// and transparency so all of them look the same.
pub(crate) fn glass_fill(settings: &Settings, light: bool) -> Color32 {
    let [r, g, b] = settings
        .control_center_tint()
        .unwrap_or_else(|| crate::dock_features::glass_base(light));
    let alpha =
        crate::dock_features::glass_alpha(settings.opacity, settings.glass_transparency, true);
    Color32::from_rgb(r, g, b).gamma_multiply(alpha.round() / 255.0)
}

/// Tell the surfaces drawn in this viewport which glass is behind them. `None`
/// means no blur is showing, so they paint their solid background.
pub(crate) fn set_surface_glass(ctx: &Context, fill: Option<Color32>) {
    let id = Id::new(("surface-glass", ctx.viewport_id()));
    ctx.data_mut(|d| d.insert_temp(id, fill));
}

fn surface_glass(ctx: &Context) -> Option<Color32> {
    let id = Id::new(("surface-glass", ctx.viewport_id()));
    ctx.data(|d| d.get_temp::<Option<Color32>>(id)).flatten()
}
/// Opacity of the blur under the Control Center. Windows blurs so strongly that
/// nothing behind stays recognisable and the panel passes for a solid one, so
/// the rest of this lets the real windows show through.
pub(crate) const QUICK_BLUR: f32 = 0.95;
/// Gaussian standard deviation in DIPs; start at Figma's background blur value and visually verify.
pub(crate) const QUICK_BLUR_SIGMA: f32 = 48.0;

fn paint_quick_shell(painter: &Painter, rect: Rect, p: Palette) {
    painter.rect_filled(rect, QUICK_RADIUS, p.panel);
    painter.rect_stroke(
        rect.shrink(0.5),
        QUICK_RADIUS - 0.5,
        Stroke::new(1.0_f32, p.border),
    );
}

/// Draw Control Center without side effects unless a control is acted on.
#[cfg(test)]
pub fn quick(ui: &mut Ui, rect: Rect, state: State<'_>, out: &mut Vec<Command>) {
    let _ = quick_with_media(ui, rect, state, false, false, None, None, out);
}

pub(crate) fn quick_panel_height(width: f32, settings: &Settings, show_media: bool) -> f32 {
    QuickLayout::with_settings(
        Rect::from_min_size(Pos2::ZERO, vec2(width, QUICK_HEIGHT)),
        settings,
    )
    .height()
        + if show_media { QUICK_MEDIA_HEIGHT } else { 0.0 }
}

#[cfg(test)]
pub fn quick_with_media(
    ui: &mut Ui,
    rect: Rect,
    state: State<'_>,
    native_glass: bool,
    show_media: bool,
    media: Option<&crate::platform::media::NowPlaying>,
    artwork: Option<&TextureHandle>,
    out: &mut Vec<Command>,
) -> Option<crate::platform::media::Action> {
    quick_with_preferences(
        ui,
        rect,
        state,
        &Settings::default(),
        native_glass,
        show_media,
        media,
        artwork,
        out,
    )
}

pub(crate) fn quick_with_preferences(
    ui: &mut Ui,
    rect: Rect,
    state: State<'_>,
    preferences: &Settings,
    native_glass: bool,
    show_media: bool,
    media: Option<&crate::platform::media::NowPlaying>,
    artwork: Option<&TextureHandle>,
    out: &mut Vec<Command>,
) -> Option<crate::platform::media::Action> {
    let height = quick_panel_height(rect.width(), preferences, show_media);
    let light = state.light;
    let mut p = quick_palette(light);
    if native_glass {
        p.panel = glass_fill(preferences, light);
    } else if let Some([r, g, b]) = preferences.control_center_tint() {
        p.panel = Color32::from_rgb(r, g, b).gamma_multiply(0.98);
    }
    paint_quick_shell(ui.painter(), rect, p);
    let mut render = |ui: &mut Ui, bounds: Rect| {
        let l = QuickLayout::with_settings(bounds, preferences);
        quick_content(ui, &l, &state, out);
        if !show_media {
            return None;
        }
        let card = l.media_rect(bounds);
        if let Some(media) = media {
            match paint_media_strip(ui, card, light, media, artwork, true) {
                Some(MediaStripAction::Transport(action)) => Some(action),
                _ => None,
            }
        } else {
            use crate::platform::media::Action;
            quick_module(ui.painter(), card, p);
            if let Some(layout) = MediaLayout::with_artwork(card.shrink2(vec2(6., 4.)), 48.) {
                if let Some(r) = layout.artwork {
                    ui.painter().rect_filled(r, 7., quick_icon_background(p));
                    let center = r.center();
                    ui.painter()
                        .circle_filled(center + vec2(-4., 6.), 4., p.muted);
                    ui.painter().line_segment(
                        [center + vec2(0., 6.), center + vec2(0., -8.)],
                        Stroke::new(2.0_f32, p.muted),
                    );
                    ui.painter().line_segment(
                        [center + vec2(0., -8.), center + vec2(7., -5.)],
                        Stroke::new(2.0_f32, p.muted),
                    );
                }
                if let Some(r) = layout.title {
                    fitted(ui.painter(), r, "Nothing playing", 13., p.muted);
                }
                let dim = p.muted.gamma_multiply(0.55);
                if let Some(r) = layout.previous {
                    media_glyph(ui.painter(), r.center(), Action::Previous, dim);
                }
                media_glyph(ui.painter(), layout.play_pause.center(), Action::Play, dim);
                if let Some(r) = layout.next {
                    media_glyph(ui.painter(), r.center(), Action::Next, dim);
                }
            }
            None
        }
    };
    if rect.height() >= height - 0.5 {
        let mut child = sub_ui(ui, rect);
        return render(&mut child, rect);
    }
    let bounds = rect.shrink(4.);
    let mut body = sub_ui(ui, bounds);
    ScrollArea::vertical()
        .id_salt("quick-small")
        .max_height(bounds.height())
        .auto_shrink([false, false])
        .show(&mut body, |ui| {
            let width = ui.available_width();
            let height = quick_panel_height(width, preferences, show_media);
            let (r, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
            let mut child = sub_ui(ui, r);
            render(&mut child, r)
        })
        .inner
}

fn quick_content(ui: &mut Ui, l: &QuickLayout, state: &State<'_>, out: &mut Vec<Command>) {
    let p = quick_palette(state.light);
    let header = l.header();
    let settings = Rect::from_center_size(
        pos2(header.right() - 12., header.center().y),
        vec2(24., 24.),
    );
    let title = Rect::from_min_max(header.min, pos2(settings.left() - 5., header.bottom()));
    if let Some(notice) = state.notice {
        let color = if notice.starts_with("Failed") {
            p.danger
        } else {
            p.text
        };
        fitted(ui.painter(), title, notice, QUICK_TEXT, color);
        let details = match error_suggestion(notice) {
            Some(hint) => format!("{notice}\n\nWhat to try: {hint}"),
            None => notice.to_owned(),
        };
        ui.interact(title, Id::new("quick-notice"), Sense::hover())
            .on_hover_text(details);
    } else {
        // A single restrained heading; no redundant status chips.
        fitted(ui.painter(), title, "Control Center", 17.5, p.text);
    }
    if quick_icon_button(
        ui,
        settings,
        p,
        "quick-settings",
        Icon::Gear,
        true,
        "Control Center settings",
    ) {
        open_settings_link(ui.ctx(), SettingsTab::ControlCenter, ());
        out.push(Command::Settings);
    }
    quick_tiles(ui, p, l, state, out);
    quick_sliders(ui, p, l, state, out);
}

/// Wi-Fi tile contents: `(name, subtitle)`.
fn wifi_summary(state: &State<'_>) -> (String, String) {
    let name = state.net.ssid.clone().unwrap_or_else(|| "Wi-Fi".into());
    let sub = if state.net.ssid.is_some() {
        format!("{}% signal", state.net.signal)
    } else if state.radios.wifi == Some(false) {
        "Off".into()
    } else if state.net.internet {
        "Internet available".into()
    } else if state.radios.wifi == Some(true) {
        "On".into()
    } else {
        "Windows settings".into()
    };
    (name, sub)
}

/// Bluetooth tile contents: `(name, subtitle)`.
fn bluetooth_summary(radios: &RadioSnapshot) -> (String, String) {
    let name = radios
        .connected
        .first()
        .cloned()
        .unwrap_or_else(|| "Bluetooth".into());
    let sub = match radios.connected.len() {
        0 => match radios.bluetooth {
            Some(true) => "On",
            Some(false) => "Off",
            None => "Windows settings",
        }
        .into(),
        1 => "Connected".into(),
        n => format!("{n} connected"),
    };
    (name, sub)
}

fn quick_tiles(
    ui: &mut Ui,
    p: Palette,
    l: &QuickLayout,
    state: &State<'_>,
    out: &mut Vec<Command>,
) {
    let (wifi_name, wifi_sub) = wifi_summary(state);
    let wifi_sub = if wifi_name == "Wi-Fi" {
        wifi_sub
    } else {
        wifi_name
    };
    let (bt_name, bt_sub) = bluetooth_summary(state.radios);
    let bt_sub = if bt_name == "Bluetooth" {
        bt_sub
    } else {
        bt_name
    };
    let wifi_main = state
        .radios
        .wifi
        .map_or(Command::View(Page::Wifi), |on| Command::Wifi(!on));
    let bt_main = state
        .radios
        .bluetooth
        .map_or(Command::View(Page::Bluetooth), |on| Command::Bluetooth(!on));

    let wifi_rect = l.tile_rect(0, 0);
    let bt_rect = l.tile_rect(1, 0);
    for (rect, t) in [
        (
            wifi_rect,
            Tile {
                id: "wifi",
                icon: Icon::Wifi,
                name: "Wi-Fi",
                subtitle: &wifi_sub,
                active: state.radios.wifi == Some(true) || state.net.ssid.is_some(),
                enabled: true,
                main: wifi_main,
                details: Some(Command::View(Page::Wifi)),
            },
        ),
        (
            bt_rect,
            Tile {
                id: "bt",
                icon: Icon::Bluetooth,
                name: "Bluetooth",
                subtitle: &bt_sub,
                active: state.radios.bluetooth == Some(true),
                enabled: true,
                main: bt_main,
                details: Some(Command::View(Page::Bluetooth)),
            },
        ),
    ] {
        tile(ui, rect, p, t, out);
    }
    use crate::platform::native_quick::Switch;
    for (col, id, icon, name, which, status, settings_uri) in [
        (
            0,
            "plane",
            Icon::Airplane,
            "Airplane mode",
            Switch::Airplane,
            state.native_switches.airplane,
            uri::AIRPLANE,
        ),
        (
            1,
            "night",
            Icon::Moon,
            "Night light",
            Switch::NightLight,
            state.native_switches.night_light,
            uri::NIGHT_LIGHT,
        ),
    ] {
        if (col == 0 && !l.airplane) || (col == 1 && !l.night) {
            continue;
        }
        let rect = l.tile_rect(if col == 1 && !l.airplane { 0 } else { col }, 1);
        let pending = state.native_switches.pending;
        let subtitle = if pending == Some(which) {
            "Applying…"
        } else {
            // Cached status is last verified, not a live OS query. Clicking
            // always rereads the actual Windows state before toggling.
            match status {
                Some(true) => "On",
                Some(false) => "Off",
                None => "Click to toggle",
            }
        };
        let main = Command::ToggleNative(which);
        tile(
            ui,
            rect,
            p,
            Tile {
                id,
                icon,
                name,
                subtitle,
                active: status == Some(true),
                enabled: pending.is_none(),
                main,
                details: if which == Switch::Airplane {
                    Some(Command::Uri(settings_uri))
                } else {
                    None
                },
            },
            out,
        );
        if ui.input(|i| {
            i.pointer.secondary_clicked()
                && i.pointer
                    .interact_pos()
                    .is_some_and(|pos| rect.contains(pos))
        }) {
            out.push(Command::Uri(settings_uri));
        }
    }
}

const KNOB_RADIUS: f32 = 7.0;
/// How far the knob may reach past either end of its bar.
const KNOB_OVERHANG: f32 = 4.0;

/// Pill-shaped track and thumb with the same geometry for pointer and keyboard
/// input. No native-shell changes: only emit actual user-driven commands.
fn quick_level(
    ui: &mut Ui,
    rect: Rect,
    p: Palette,
    id: &'static str,
    name: &'static str,
    value: Option<u8>,
) -> Option<u8> {
    let enabled = value.is_some();
    let response = ui.interact(
        rect,
        Id::new(("quick-level", id)),
        if enabled {
            Sense::click_and_drag()
        } else {
            Sense::hover()
        },
    );
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Slider, enabled, name));
    let x0 = rect.left() + KNOB_RADIUS;
    let x1 = (rect.right() - KNOB_RADIUS).max(x0 + 1.);
    let current = value.unwrap_or(0).min(100);
    let mut next = current;
    if enabled {
        if response.clicked() || response.drag_started() {
            response.request_focus();
        }
        if response.clicked() || response.dragged() || response.is_pointer_button_down_on() {
            if let Some(pos) = response.interact_pointer_pos() {
                next = (((pos.x - x0) / (x1 - x0)).clamp(0., 1.) * 100.).round() as u8;
            }
        }
        if response.has_focus() {
            let change = ui.input(|i| {
                let up = i.key_pressed(Key::ArrowRight) || i.key_pressed(Key::ArrowUp);
                let down = i.key_pressed(Key::ArrowLeft) || i.key_pressed(Key::ArrowDown);
                if i.key_pressed(Key::Home) {
                    -100
                } else if i.key_pressed(Key::End) {
                    100
                } else if up {
                    5
                } else if down {
                    -5
                } else {
                    0
                }
            });
            next = (next as i16 + change).clamp(0, 100) as u8;
        }
    }
    let painter = ui.painter();
    let cy = rect.center().y;
    let track = Rect::from_min_max(
        pos2(rect.left() + KNOB_OVERHANG, cy - 4.),
        pos2(rect.right() - KNOB_OVERHANG, cy + 4.),
    );
    let (rail, fill) = if quick_light(p) {
        (Color32::from_black_alpha(60), Color32::from_gray(64))
    } else {
        let bar = Color32::from_gray(217);
        (bar.gamma_multiply(0.35), bar)
    };
    painter.rect_filled(track, 4., rail);
    if enabled {
        let knob = x0 + (x1 - x0) * (next as f32 / 100.);
        let selected = Rect::from_min_max(track.min, pos2(knob, track.bottom()));
        if selected.is_positive() {
            painter.rect_filled(selected, 4., fill);
        }
        let c = pos2(knob, cy);
        painter.circle_filled(c, KNOB_RADIUS, fill);
        if quick_light(p) {
            painter.circle_stroke(
                c,
                KNOB_RADIUS,
                Stroke::new(0.8_f32, Color32::from_black_alpha(40)),
            );
        }
        if response.has_focus() {
            focus_ring(painter, rect.shrink2(vec2(0., 4.)), 9., p);
        }
        response
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(format!("{name}: {next}%"));
    } else {
        response.on_hover_text(format!("{name} is unavailable on this device"));
    }
    enabled.then_some(next)
}

fn quick_sliders(
    ui: &mut Ui,
    p: Palette,
    l: &QuickLayout,
    state: &State<'_>,
    out: &mut Vec<Command>,
) {
    let audio = state.audio;
    let volume = audio
        .available
        .then(|| (audio.level * 100.).round().clamp(0., 100.) as u8);
    for (row, title, id, current, icon, details, tip) in [
        (
            0,
            "Display",
            "brightness",
            state.brightness,
            Icon::Sun,
            Page::Display,
            "Display settings",
        ),
        (
            1,
            "Sound",
            "volume",
            volume,
            if audio.muted {
                Icon::Mute
            } else {
                Icon::Volume
            },
            Page::Sound,
            "Choose audio output",
        ),
    ] {
        if (row == 0 && !l.display) || (row == 1 && !l.sound) {
            continue;
        }
        let card = l.slider_card(row);
        quick_module(ui.painter(), card, p);
        let title_rect = Rect::from_min_max(
            pos2(card.left() + 43., card.top() + 6.),
            pos2(card.right() - 90., card.top() + 25.),
        );
        fitted(ui.painter(), title_rect, title, QUICK_TEXT, p.text);
        if row == 0 {
            glyph(
                ui.painter(),
                l.leading_button(row).center(),
                icon,
                if current.is_some() { p.text } else { p.muted },
            );
        } else if quick_icon_button(
            ui,
            l.leading_button(row),
            p,
            "mute",
            icon,
            audio.available,
            if audio.muted { "Unmute" } else { "Mute" },
        ) {
            out.push(Command::Mute);
        }
        let next = quick_level(ui, l.slider_rect(row), p, id, title, current);
        if next != current {
            if let Some(n) = next {
                if row == 0 {
                    out.push(Command::Brightness(n));
                } else {
                    out.push(Command::Volume(n as f32 / 100.));
                }
            }
        }
        // Values sit in the module's title line, never on the draggable track.
        let shown = next.map_or_else(|| "Unavailable".to_owned(), |n| format!("{n}%"));
        text(
            ui.painter(),
            pos2(card.right() - 16., card.top() + 15.5),
            Align2::RIGHT_CENTER,
            &shown,
            QUICK_TEXT,
            p.text,
        );
        let output_tip = if row == 1 && !audio.device.trim().is_empty() {
            format!("{tip} · {}", audio.device)
        } else {
            tip.to_owned()
        };
        if quick_icon_button(
            ui,
            l.trailing_button(row),
            p,
            if row == 0 {
                "display-details"
            } else {
                "sound-details"
            },
            Icon::Chevron,
            true,
            &output_tip,
        ) {
            out.push(Command::View(details));
        }
    }
}

// ---------------------------------------------------------------------------
// DesktopUI settings
// ---------------------------------------------------------------------------

fn required_artwork() -> [(&'static str, &'static [u8]); 16] {
    [
        (
            "Application",
            include_bytes!(concat!(env!("OUT_DIR"), "/DesktopUI.ico")).as_slice(),
        ),
        (
            "Start",
            include_bytes!(concat!(env!("OUT_DIR"), "/DesktopUI-startmenu.ico")).as_slice(),
        ),
        ("Settings light", settings_app_artwork(true).1),
        ("Settings dark", settings_app_artwork(false).1),
        ("Recycle Bin empty", recycle_bin_artwork(false).1),
        ("Recycle Bin full", recycle_bin_artwork(true).1),
        (
            "General light",
            tab_artwork(SettingsTab::System, Palette::new(true)).1,
        ),
        (
            "General dark",
            tab_artwork(SettingsTab::System, Palette::new(false)).1,
        ),
        (
            "Updates light",
            tab_artwork(SettingsTab::Updates, Palette::new(true)).1,
        ),
        (
            "Updates dark",
            tab_artwork(SettingsTab::Updates, Palette::new(false)).1,
        ),
        (
            "About light",
            tab_artwork(SettingsTab::About, Palette::new(true)).1,
        ),
        (
            "About dark",
            tab_artwork(SettingsTab::About, Palette::new(false)).1,
        ),
        (
            "Check light",
            include_bytes!(concat!(env!("OUT_DIR"), "/CheckForUpdsBlack.ico")).as_slice(),
        ),
        (
            "Check dark",
            include_bytes!(concat!(env!("OUT_DIR"), "/CheckForUpdsIconWhite.ico")).as_slice(),
        ),
        (
            "Desktop light",
            include_bytes!(concat!(env!("OUT_DIR"), "/DesktopDockDark.ico")).as_slice(),
        ),
        (
            "Desktop dark",
            include_bytes!(concat!(env!("OUT_DIR"), "/DesktopDockWhite.ico")).as_slice(),
        ),
    ]
}

pub(crate) fn invalid_embedded_artwork() -> &'static [&'static str] {
    static INVALID: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
    INVALID
        .get_or_init(|| {
            required_artwork()
                .into_iter()
                .filter_map(|(name, bytes)| {
                    ::image::load_from_memory_with_format(bytes, ::image::ImageFormat::Ico)
                        .is_err()
                        .then_some(name)
                })
                .collect()
        })
        .as_slice()
}

#[cfg(test)]
#[test]
fn required_release_artwork_decodes() {
    if option_env!("DESKTOPUI_REQUIRE_ICONS") == Some("1") {
        assert!(
            invalid_embedded_artwork().is_empty(),
            "{:?}",
            invalid_embedded_artwork()
        );
    }
}

#[cfg(test)]
#[test]
fn known_conflict_names_are_matched_exactly() {
    assert_eq!(conflicting_app(Path::new("TaskbarX.exe")), Some("TaskbarX"));
    assert_eq!(conflicting_app(Path::new("NotTaskbarX.exe")), None);
}

fn themed_settings_icon(p: Palette, desktop: bool) -> (&'static str, &'static [u8]) {
    match (desktop, quick_light(p)) {
        (true, true) => (
            "desktop-light",
            include_bytes!(concat!(env!("OUT_DIR"), "/DesktopDockDark.ico")),
        ),
        (true, false) => (
            "desktop-dark",
            include_bytes!(concat!(env!("OUT_DIR"), "/DesktopDockWhite.ico")),
        ),
        (false, true) => (
            "check-update-light",
            include_bytes!(concat!(env!("OUT_DIR"), "/CheckForUpdsBlack.ico")),
        ),
        (false, false) => (
            "check-update-dark",
            include_bytes!(concat!(env!("OUT_DIR"), "/CheckForUpdsIconWhite.ico")),
        ),
    }
}

fn paint_themed_settings_icon(painter: &Painter, rect: Rect, p: Palette, desktop: bool) -> bool {
    let (key, bytes) = themed_settings_icon(p, desktop);
    paint_embedded_icon(painter, rect, key, bytes)
}

// One artwork binding for both the sidebar and the category landing page.
fn tab_artwork(tab: SettingsTab, p: Palette) -> (&'static str, &'static [u8]) {
    match tab {
        SettingsTab::System => {
            if quick_light(p) {
                (
                    "general-artwork-light",
                    include_bytes!(concat!(env!("OUT_DIR"), "/SettingsGeneral-Light.ico")),
                )
            } else {
                (
                    "general-artwork-dark",
                    include_bytes!(concat!(env!("OUT_DIR"), "/SettingsGeneral-Dark.ico")),
                )
            }
        }
        SettingsTab::Appearance => themed_settings_icon(p, true),
        SettingsTab::Updates => {
            if quick_light(p) {
                (
                    "updates-artwork-light",
                    include_bytes!(concat!(env!("OUT_DIR"), "/SettingsSoftware-Light.ico")),
                )
            } else {
                (
                    "updates-artwork-dark",
                    include_bytes!(concat!(env!("OUT_DIR"), "/SettingsSoftware-Icon.ico")),
                )
            }
        }
        SettingsTab::About => {
            let light =
                include_bytes!(concat!(env!("OUT_DIR"), "/SettingAbout-Light.ico")).as_slice();
            let dark =
                include_bytes!(concat!(env!("OUT_DIR"), "/SettingAbout-Icon.ico")).as_slice();
            if (quick_light(p) && !light.is_empty()) || dark.is_empty() {
                ("about-artwork-light", light)
            } else {
                ("about-artwork-dark", dark)
            }
        }
        SettingsTab::ControlCenter => {
            if quick_light(p) {
                (
                    "controlcenter-artwork-light",
                    include_bytes!(concat!(env!("OUT_DIR"), "/SettingsControlCenter-Light.ico")),
                )
            } else {
                (
                    "controlcenter-artwork-dark",
                    include_bytes!(concat!(env!("OUT_DIR"), "/SettingsControlCenter-Dark.ico")),
                )
            }
        }
        SettingsTab::Privacy => {
            if quick_light(p) {
                (
                    "privacysafety-artwork-light",
                    include_bytes!(concat!(env!("OUT_DIR"), "/SettingsPrivacySafety-Light.ico")),
                )
            } else {
                (
                    "privacysafety-artwork-dark",
                    include_bytes!(concat!(env!("OUT_DIR"), "/SettingsPrivacySafety-Dark.ico")),
                )
            }
        }
        SettingsTab::Issues => {
            if quick_light(p) {
                (
                    "issues-artwork-light",
                    include_bytes!(concat!(env!("OUT_DIR"), "/SettingsIssues-Light.ico")),
                )
            } else {
                (
                    "issues-artwork-dark",
                    include_bytes!(concat!(env!("OUT_DIR"), "/SettingsIssues-Dark.ico")),
                )
            }
        }
    }
}

#[cfg(test)]
#[test]
fn general_artwork_follows_theme_in_both_settings_layouts() {
    for modern in [false, true] {
        let (light_key, light_bytes) =
            tab_artwork(SettingsTab::System, Palette::for_settings(true, modern));
        let (dark_key, dark_bytes) =
            tab_artwork(SettingsTab::System, Palette::for_settings(false, modern));
        assert_ne!(
            light_key, dark_key,
            "Each theme needs its own texture cache"
        );
        assert_eq!(
            light_bytes,
            include_bytes!(concat!(env!("OUT_DIR"), "/SettingsGeneral-Light.ico")).as_slice()
        );
        assert_eq!(
            dark_bytes,
            include_bytes!(concat!(env!("OUT_DIR"), "/SettingsGeneral-Dark.ico")).as_slice()
        );
    }
}

fn nav_glyph(icon: NavIcon) -> Icon {
    match icon {
        NavIcon::Gear => Icon::Gear,
        NavIcon::Sliders => Icon::Sliders,
        NavIcon::Sun => Icon::Sun,
        NavIcon::Refresh | NavIcon::UpdateCheck => Icon::Refresh,
        NavIcon::Chevron => Icon::Chevron,
    }
}

/// Shared navigation for both Settings layouts and every category.
fn section_navigation<P>(
    ui: &mut Ui,
    p: Palette,
    tab: SettingsTab,
    entries: &[Section<P>],
    animate: bool,
) -> P
where
    P: Copy + Default + Eq + std::hash::Hash + Send + Sync + 'static,
{
    let id = Id::new(tab.id());
    let previous = ui
        .ctx()
        .data_mut(|d| d.get_temp::<P>(id).unwrap_or_default());
    let home = P::default();
    let mut page = previous;
    if page != home
        && ui
            .add(
                Button::new(RichText::new(format!("‹  {}", tab.label())).color(p.accent))
                    .frame(false),
            )
            .clicked()
    {
        page = home;
    }
    // A page set by a direct link or search is handled exactly like a menu click.
    let now = ui.ctx().input(|i| i.time);
    let (changed, started) = ui.ctx().data_mut(|d| {
        let (last, start) = d
            .get_temp::<(P, f64)>(id.with("transition"))
            .unwrap_or((page, now));
        let changed = last != page;
        let started = if changed { now } else { start };
        d.insert_temp(id.with("transition"), (page, started));
        (changed, started)
    });
    if changed {
        ui.scroll_to_cursor(Some(Align::Min));
    }
    if animate && page != home {
        let progress = ((now - started) / 0.16).clamp(0.0, 1.0) as f32;
        ui.set_opacity(0.75 + 0.25 * progress);
        if progress < 1.0 {
            ui.ctx().request_repaint();
        }
    }

    let rendered = page;
    if rendered == home {
        ui.vertical_centered(|ui| {
            ui.add_space(12.0);
            let (rect, _) = ui.allocate_exact_size(vec2(68.0, 68.0), Sense::hover());
            let (key, bytes) = tab_artwork(tab, p);
            if !paint_embedded_icon(ui.painter(), rect, key, bytes) {
                ui.painter().rect_filled(rect, 18.0, p.tile);
                glyph(ui.painter(), rect.center(), Icon::Gear, p.text);
            }
            ui.label(RichText::new(tab.label()).size(26.0).strong().color(p.text));
            ui.label(RichText::new(tab.description()).size(13.0).color(p.muted));
            ui.add_space(10.0);
        });
        Frame::none()
            .fill(p.tile)
            .stroke(Stroke::new(1.0_f32, p.border))
            .rounding(10.0_f32)
            .inner_margin(5.0_f32)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 2.0;
                for (index, entry) in entries.iter().enumerate() {
                    if index > 0 {
                        ui.separator();
                    }
                    if ui
                        .push_id(entry.page, |ui| {
                            settings_nav_row_inner(ui, p, entry.label, entry.icon, true)
                        })
                        .inner
                    {
                        page = entry.page;
                    }
                }
            });
    } else {
        let entry = entries
            .iter()
            .find(|entry| entry.page == rendered)
            .expect("Missing settings page");
        // The update-check card contains its own title and icon.
        if tab != SettingsTab::Updates || entry.icon != NavIcon::UpdateCheck {
            ui.label(
                RichText::new(entry.label)
                    .size(if ui.available_width() < 340.0 {
                        23.0
                    } else {
                        27.0
                    })
                    .strong()
                    .color(p.text),
            );
            if !entry.detail.is_empty() {
                ui.label(RichText::new(entry.detail).size(14.0).color(p.muted));
            }
            ui.add_space(8.0);
        }
    }
    if previous != page {
        ui.ctx().data_mut(|d| d.insert_temp(id, page));
        ui.ctx().request_repaint();
    }
    rendered
}

fn open_settings_link<P: Copy + Send + Sync + 'static>(ctx: &Context, tab: SettingsTab, page: P) {
    ctx.data_mut(|d| {
        d.insert_temp(Id::new(tab.id()), page);
        d.insert_temp(Id::new("settings-direct-tab"), Some(tab));
        d.insert_temp(Id::new("settings-search"), String::new());
        d.insert_temp(Id::new("individual-settings-search"), String::new());
        d.remove::<String>(Id::new("setting-anchor"));
    });
    ctx.request_repaint();
}

fn take_settings_link(ctx: &Context) -> Option<SettingsTab> {
    ctx.data_mut(|d| {
        let id = Id::new("settings-direct-tab");
        let destination = d.get_temp::<Option<SettingsTab>>(id).flatten();
        d.insert_temp(id, None::<SettingsTab>);
        destination
    })
}

/// Read-only device summary, collected once off the UI thread.
fn device_summary() -> Option<&'static Vec<(String, String)>> {
    use std::sync::{Once, OnceLock};
    static START: Once = Once::new();
    static DATA: OnceLock<Vec<(String, String)>> = OnceLock::new();
    START.call_once(|| {
        std::thread::spawn(|| {
            let mut rows = Vec::new();
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                let script = r#"$ErrorActionPreference='Stop'; $c=Get-CimInstance Win32_ComputerSystem; $o=Get-CimInstance Win32_OperatingSystem; $p=Get-CimInstance Win32_Processor | Select-Object -First 1; $g=Get-CimInstance Win32_VideoController | Select-Object -ExpandProperty Name; $d=Get-CimInstance Win32_LogicalDisk -Filter ("DeviceID='"+$env:SystemDrive+"'"); [ordered]@{'Device name'=$c.Name;'Model'=($c.Manufacturer+' '+$c.Model);'Processor'=$p.Name;'Graphics'=($g -join ', ');'Memory'=('{0:N1} GB' -f ($c.TotalPhysicalMemory/1GB));'Windows'=($o.Caption+' (build '+$o.BuildNumber+')');'System type'=$o.OSArchitecture;'System drive'=('{0:N1} GB available of {1:N1} GB' -f ($d.FreeSpace/1GB),($d.Size/1GB))} | ConvertTo-Json -Compress"#;
                let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
                let powershell = std::path::PathBuf::from(root)
                    .join("System32/WindowsPowerShell/v1.0/powershell.exe");
                if let Ok(output) = std::process::Command::new(powershell)
                    .args(["-NoProfile", "-NonInteractive", "-Command", script])
                    .creation_flags(0x08000000).output() {
                    if output.status.success() {
                        if let Ok(data) = serde_json::from_slice::<serde_json::Value>(&output.stdout) {
                            for key in ["Device name", "Model", "Processor", "Graphics", "Memory", "Windows", "System type", "System drive"] {
                                if let Some(value) = data.get(key).and_then(|v| v.as_str()) {
                                    rows.push((key.to_owned(), value.to_owned()));
                                }
                            }
                        }
                    }
                }
            }
            let _ = DATA.set(rows);
        });
    });
    DATA.get()
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Compatibility {
    pub brightness: bool,
    pub acrylic: Option<bool>,
    pub airplane: Option<bool>,
    pub night_light: Option<bool>,
    pub safe_mode: bool,
    pub monitors: usize,
}

#[derive(Clone, Default)]
pub(crate) struct ReleaseSafetyState {
    pub preview_seconds: Option<u64>,
    pub history: Vec<Vec<String>>,
    pub presentation: bool,
    pub remote: bool,
    pub os_reduced_motion: bool,
    pub constrained_memory: bool,
    pub idle_displays: usize,
    pub idle_session: bool,
    pub health_misses: u64,
    pub paused: bool,
    pub texture_bytes: usize,
    pub settings_pending: bool,
    pub repair_pending: bool,
}

pub(crate) fn set_release_safety_state(ctx: &Context, state: ReleaseSafetyState) {
    ctx.data_mut(|d| d.insert_temp(Id::new("release-safety-state"), state));
}

fn release_safety_state(ctx: &Context) -> ReleaseSafetyState {
    ctx.data_mut(|d| {
        d.get_temp::<ReleaseSafetyState>(Id::new("release-safety-state"))
            .unwrap_or_default()
    })
}

pub(crate) fn clear_diagnostic_log() {
    diagnostics_log()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
}

pub(crate) fn set_compatibility(ctx: &Context, value: Compatibility) {
    ctx.data_mut(|d| d.insert_temp(Id::new("desktopui-compatibility"), value));
}

#[derive(Clone)]
struct DisplayInfo {
    device: String,
    label: String,
    width: i32,
    height: i32,
    scale: u32,
    refresh_hz: u32,
    primary: bool,
}

pub(crate) fn set_display_info(ctx: &Context, monitors: &[crate::platform::monitors::Mon]) {
    let displays: Vec<_> = monitors
        .iter()
        .map(|m| DisplayInfo {
            device: m.identity(),
            label: m.label(),
            width: m.full.right - m.full.left,
            height: m.full.bottom - m.full.top,
            scale: (m.scale() * 100.0).round() as u32,
            refresh_hz: m.refresh_hz,
            primary: m.primary,
        })
        .collect();
    ctx.data_mut(|d| d.insert_temp(Id::new("desktopui-display-info"), displays));
}
/// Eframe submits related viewports together. Use the slowest active dock
/// display so the shared animation loop cannot run faster than one of them.
fn display_frame_ceiling(displays: &[DisplayInfo], settings: &Settings) -> u32 {
    let normalize = |hz: u32| {
        if hz > 1 {
            hz.min(crate::settings::MAX_REFRESH_HZ)
        } else {
            crate::settings::UNKNOWN_REFRESH_HZ
        }
    };
    let primary = displays
        .get(settings.monitor)
        .map_or(crate::settings::UNKNOWN_REFRESH_HZ, |d| {
            normalize(d.refresh_hz)
        });
    displays
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != settings.monitor)
        .take(usize::from(settings.dock_display_count.saturating_sub(1)))
        .fold(primary, |limit, (_, d)| limit.min(normalize(d.refresh_hz)))
}
fn display_info(ctx: &Context) -> Vec<DisplayInfo> {
    ctx.data_mut(|d| {
        d.get_temp::<Vec<DisplayInfo>>(Id::new("desktopui-display-info"))
            .unwrap_or_default()
    })
}

static DIAGNOSTIC_LOGGING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
static STARTED_AT: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
static WORKERS_READY: std::sync::OnceLock<std::time::Duration> = std::sync::OnceLock::new();
static STARTUP_STAGES: std::sync::Mutex<Vec<(&'static str, std::time::Duration)>> =
    std::sync::Mutex::new(Vec::new());
pub(crate) fn record_startup_stage(name: &'static str) {
    if let Some(start) = STARTED_AT.get() {
        let mut stages = STARTUP_STAGES.lock().unwrap_or_else(|e| e.into_inner());
        if stages.len() < 12 {
            stages.push((name, start.elapsed()));
        }
    }
}
static FIRST_FRAME: std::sync::OnceLock<std::time::Duration> = std::sync::OnceLock::new();
static CONFLICTS: std::sync::Mutex<ConflictSources> = std::sync::Mutex::new(ConflictSources {
    windows: Vec::new(),
    background: Vec::new(),
    scan_limited: None,
    scan_received: None,
    unidentified_external_modules: false,
});

pub(crate) fn start_measurement() {
    let _ = STARTED_AT.set(std::time::Instant::now());
}

pub(crate) fn record_workers_ready() {
    if let Some(start) = STARTED_AT.get() {
        let _ = WORKERS_READY.set(start.elapsed());
    }
}

pub(crate) fn record_first_frame() {
    if let Some(start) = STARTED_AT.get() {
        let _ = FIRST_FRAME.set(start.elapsed());
    }
}

pub(crate) fn set_diagnostic_logging(enabled: bool) {
    use std::sync::atomic::Ordering;
    if DIAGNOSTIC_LOGGING.swap(enabled, Ordering::Relaxed) && !enabled {
        diagnostics_log()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }
}

fn conflicting_app(exe: &Path) -> Option<&'static str> {
    crate::platform::compatibility::process_name(exe.file_name()?.to_str()?)
}

#[derive(Default)]
struct ConflictSources {
    windows: Vec<&'static str>,
    background: Vec<&'static str>,
    scan_limited: Option<bool>,
    scan_received: Option<std::time::Instant>,
    unidentified_external_modules: bool,
}
impl ConflictSources {
    fn combined(&self) -> Vec<&'static str> {
        let mut found: Vec<_> = self
            .windows
            .iter()
            .chain(&self.background)
            .copied()
            .collect();
        found.sort_unstable();
        found.dedup();
        found
    }
}

fn set_conflict_source(found: Vec<&'static str>, coverage: Option<(bool, bool)>) -> Option<String> {
    let mut state = CONFLICTS.lock().unwrap_or_else(|e| e.into_inner());
    let previous = state.combined();
    if let Some((limited, unidentified)) = coverage {
        state.background = found;
        state.scan_limited = Some(limited);
        state.scan_received = Some(std::time::Instant::now());
        state.unidentified_external_modules = unidentified;
    } else {
        state.windows = found;
    }
    let current = state.combined();
    if previous == current || current.is_empty() {
        None
    } else {
        Some(format!("Possible taskbar conflict: {}. Consider Floating mode or disabling overlapping features.", current.join(", ")))
    }
}

pub(crate) fn update_conflict_warning(windows: &[AppWindow]) -> Option<String> {
    set_conflict_source(
        windows
            .iter()
            .filter_map(|w| conflicting_app(&w.exe))
            .collect(),
        None,
    )
}

pub(crate) fn update_background_conflicts(
    report: crate::platform::compatibility::Report,
) -> Option<String> {
    set_conflict_source(
        report.found,
        Some((report.limited, report.unidentified_external_modules)),
    )
}

fn compatibility_scan_status() -> &'static str {
    let state = CONFLICTS.lock().unwrap_or_else(|e| e.into_inner());
    if state
        .scan_received
        .is_some_and(|at| at.elapsed() > std::time::Duration::from_secs(90))
    {
        return "Compatibility scan out of date; last observations may be stale";
    }
    match state.scan_limited {
        None => "Compatibility scan pending or unavailable",
        Some(true) => "Limited scan: some software could not be inspected",
        Some(false) if state.windows.is_empty() && state.background.is_empty() => {
            "No recognized taskbar conflicts detected"
        }
        Some(false) => "Compatibility scan complete: possible conflict detected",
    }
}

pub(crate) fn has_conflict_warning() -> bool {
    let state = CONFLICTS.lock().unwrap_or_else(|e| e.into_inner());
    !state.windows.is_empty() || !state.background.is_empty()
}

fn conflict_warning() -> Option<String> {
    let found = CONFLICTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .combined();
    (!found.is_empty()).then(|| {
        format!(
            "Possible taskbar conflict: {}. Use Floating mode or disable overlapping features.",
            found.join(", ")
        )
    })
}

fn startup_summary() -> String {
    let duration = |value: Option<&std::time::Duration>| {
        value
            .map(|d| format!("{:.0} ms", d.as_secs_f64() * 1000.0))
            .unwrap_or_else(|| "Not recorded".into())
    };
    let mut report = format!(
        "Startup to worker launch: {}\nStartup to first dock UI frame: {}",
        duration(WORKERS_READY.get()),
        duration(FIRST_FRAME.get())
    );
    let stages = STARTUP_STAGES.lock().unwrap_or_else(|e| e.into_inner());
    let mut previous = std::time::Duration::ZERO;
    for (name, elapsed) in stages.iter() {
        report.push_str(&format!(
            "\n{name}: {:.0} ms (stage {:.0} ms)",
            elapsed.as_secs_f64() * 1000.0,
            elapsed.saturating_sub(previous).as_secs_f64() * 1000.0
        ));
        previous = *elapsed;
    }
    report
}

fn diagnostics_log() -> &'static std::sync::Mutex<std::collections::VecDeque<String>> {
    static LOG: std::sync::OnceLock<std::sync::Mutex<std::collections::VecDeque<String>>> =
        std::sync::OnceLock::new();
    LOG.get_or_init(|| std::sync::Mutex::new(std::collections::VecDeque::new()))
}
fn diagnostic_category(message: &str) -> Option<&'static str> {
    let lower = message.to_ascii_lowercase();
    if !(lower.contains("failed")
        || lower.contains("unavailable")
        || lower.contains("error")
        || lower.starts_with("recovery:")
        || lower.starts_with("possible taskbar conflict:"))
    {
        return None;
    }
    // Allowlist categories rather than attempting to strip secrets from free
    // text (paths, filenames, URLs and usernames can be hard to recognize).
    Some(if lower.contains("checksum") || lower.contains("digest") {
        "Update integrity check failed"
    } else if lower.contains("installer") || lower.contains("update") {
        "Update or installation issue"
    } else if lower.contains("watchdog") || lower.contains("taskbar") || lower.contains("explorer")
    {
        "Taskbar integration or recovery event"
    } else if lower.contains("safe mode") {
        "Safe mode active"
    } else if lower.contains("settings") || lower.contains("preferences") {
        "Preferences issue"
    } else if lower.contains("artwork") || lower.contains("icon") {
        "Artwork or icon issue"
    } else if lower.contains("wireless")
        || lower.contains("wi-fi")
        || lower.contains("bluetooth")
        || lower.contains("network")
    {
        "Connectivity issue"
    } else if lower.contains("audio") || lower.contains("brightness") || lower.contains("radio") {
        "System control issue"
    } else if lower.contains("notification") {
        "Notification integration issue"
    } else {
        "Other local reliability event"
    })
}

pub(crate) fn record_diagnostic(message: &str) {
    if !DIAGNOSTIC_LOGGING.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let Some(category) = diagnostic_category(message) else {
        return;
    };
    let mut log = diagnostics_log().lock().unwrap_or_else(|e| e.into_inner());
    if log.back().is_some_and(|last| last == category) {
        return;
    }
    if log.len() >= 20 {
        log.pop_front();
    }
    log.push_back(category.to_owned());
}

fn compatibility_rows(info: Compatibility) -> [(&'static str, &'static str); 5] {
    let switch = |v: Option<bool>| match v {
        Some(true) => "Confirmed on",
        Some(false) => "Confirmed off",
        None => "Not yet verified",
    };
    [
        (
            "Display brightness",
            if info.brightness {
                "Control available"
            } else {
                "Unavailable / not detected"
            },
        ),
        (
            "Control Center acrylic",
            match info.acrylic {
                Some(true) => "Native surface accepted",
                Some(false) => "Tint fallback",
                None => "Not yet tested",
            },
        ),
        ("Airplane mode", switch(info.airplane)),
        ("Night light", switch(info.night_light)),
        (
            "Notification counts",
            "Requires Windows permission and app support",
        ),
    ]
}

fn diagnostics_card(ui: &mut Ui, p: Palette) {
    let info = ui.ctx().data_mut(|d| {
        d.get_temp::<Compatibility>(Id::new("desktopui-compatibility"))
            .unwrap_or_default()
    });
    settings_card(ui, p, "Compatibility", |ui| {
        for (name, status) in compatibility_rows(info) {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(name).strong().color(p.text));
                ui.label(RichText::new(status).color(p.muted));
            });
        }
        msg(ui, p, "Brightness, acrylic and native switch support are detected at runtime. Unknown does not mean unsupported.");
    });
    settings_card(ui, p, "Diagnostics & support", |ui| {
        let mut report = format!(
            "DesktopUI {}\nSafe mode: {}\nDisplays: {}\n",
            env!("CARGO_PKG_VERSION"),
            info.safe_mode,
            info.monitors
        );
        report.push_str(&format!(
            "Automatic safe mode: {}\n",
            crate::startup_health::automatic_safe_mode()
        ));
        let invalid = invalid_embedded_artwork();
        report.push_str(&format!(
            "Built-in artwork check: {}\n",
            if invalid.is_empty() {
                "OK".to_owned()
            } else {
                format!("Fallback active for {}", invalid.join(", "))
            }
        ));
        report.push_str(&format!(
            "Taskbar compatibility: {}\nKnown taskbar conflict detected: {}\n",
            compatibility_scan_status(),
            has_conflict_warning()
        ));
        if CONFLICTS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .unidentified_external_modules
        {
            report.push_str("Unidentified modules outside the Windows directory are present in the taskbar host. This alone does not identify a conflict.\n");
        }
        for (name, status) in compatibility_rows(info) {
            report.push_str(&format!("{name}: {status}\n"));
        }
        report.push_str(&format!(
            "Build revision: {}\nBuild profile: {}\n{}\n",
            env!("DESKTOPUI_BUILD_REVISION"),
            if cfg!(debug_assertions) {
                "Debug"
            } else {
                "Release"
            },
            startup_summary()
        ));
        let log = diagnostics_log().lock().unwrap_or_else(|e| e.into_inner());
        report.push_str("\nRecent session diagnostics:\n");
        if log.is_empty() {
            report.push_str("None recorded.\n");
        } else {
            for line in log.iter() {
                report.push_str(line);
                report.push('\n');
            }
        }
        drop(log);
        ui.add(Label::new(RichText::new("Only allowlisted status categories are included; no usernames, file paths, device identifiers, notification messages or raw errors. Review before sharing. Nothing is uploaded automatically.").small().color(p.muted)).wrap());
        ui.label(startup_summary());
        if info.safe_mode && crate::startup_health::automatic_safe_mode() {
            msg(ui, p, "Startup recovery is active. If runtime-health.toml is unreadable, close DesktopUI and rename that file; do not remove taskbar recovery journals.");
        }
        if let Some(warning) = conflict_warning() {
            ui.label(RichText::new(warning).color(p.danger));
        }
        ui.collapsing("View diagnostic report", |ui| {
            ui.add(Label::new(RichText::new(&report).monospace().small()).wrap());
        });
        ui.horizontal_wrapped(|ui| {
            if ui.button("Copy diagnostics").clicked() {
                ui.output_mut(|o| o.copied_text = report.clone());
            }
            if ui.button("Export diagnostics").clicked() {
                let path = crate::settings::dir().join("DesktopUI-diagnostics.txt");
                let status = match crate::settings::write_atomic(&path, report.as_bytes()) {
                    Ok(()) => {
                        "Saved DesktopUI-diagnostics.txt in your DesktopUI preferences folder."
                            .to_owned()
                    }
                    Err(_) => {
                        "Could not save report. Check available space or use Copy diagnostics."
                            .to_owned()
                    }
                };
                ui.ctx()
                    .data_mut(|d| d.insert_temp(Id::new("diagnostic-export-status"), status));
            }
            if !REPO.is_empty() {
                ui.hyperlink_to(
                    "Report a problem",
                    format!("https://github.com/{REPO}/issues/new"),
                );
            }
        });
        if let Some(status) = ui
            .ctx()
            .data_mut(|d| d.get_temp::<String>(Id::new("diagnostic-export-status")))
        {
            msg(ui, p, &status);
        }
    });
}

/// What the user chose in the welcome window this frame.
pub(crate) struct WelcomeAction {
    pub done: bool,
    pub open_settings: bool,
    pub import_pins: bool,
}

pub(crate) fn welcome_window(
    ctx: &Context,
    settings: &Settings,
    light: bool,
    show_next: &mut bool,
    importing: bool,
    import_status: Option<&str>,
) -> WelcomeAction {
    let mut p = Palette::for_settings(light, !settings.classic_settings_ui);
    if !settings.high_contrast_settings {
        p = p.on_glass(ctx, light);
    }
    let mut done = false;
    let mut open_settings = false;
    let mut import_pins = false;
    CentralPanel::default().frame(Frame::none().fill(p.panel).inner_margin(22.0)).show(ctx, |ui| {
        p.apply_settings(ui, light);
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.vertical_centered(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(80.0, 80.0), Sense::hover());
                app_logo(ui.painter(), r, light, settings.icon_shape);
                ui.label(RichText::new("Welcome to DesktopUI").size(28.0).strong().color(p.text));
                ui.label(RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION"))).color(p.muted));
            });
            ui.add_space(8.0);
            let id = Id::new("welcome-step");
            let mut step = ui.ctx().data_mut(|d| d.get_temp::<usize>(id).unwrap_or(0));
            ui.label(format!("Step {} of 3", step + 1));
            if step == 0 {
            settings_card(ui, p, "Bring your pinned apps", |ui| {
                msg(ui, p, "Copy the apps pinned to your Windows taskbar into the dock. Your taskbar stays as it is.");
                if ui.add_enabled(!importing, Button::new("Import pinned apps")).clicked() { import_pins = true; }
                if let Some(status) = import_status { msg(ui, p, status); }
            });
            settings_card(ui, p, "Make your desktop yours", |ui| {
                ui.label(RichText::new("Floating mode").strong().color(p.text));
                msg(ui, p, "Keep the Windows taskbar alongside your dock.");
                ui.label(RichText::new("Replacement mode").strong().color(p.text));
                msg(ui, p, "Choose this in Settings when you're ready to replace the Windows taskbar.");
                msg(ui, p, "Customize your dock, reveal it on hover, and explore Control Center.");
            });
            } else if step == 1 {
                settings_card(ui, p, "Privacy and system integration", |ui| {
                    msg(ui, p, "Start with the Windows taskbar intact. Advanced integrations and global shortcuts are optional. DesktopUI asks before changing Windows settings.");
                    msg(ui, p, "Privacy & Safety contains permission controls, system recovery, and local diagnostics.");
                });
            } else {
                settings_card(ui, p, "You're ready", |ui| {
                    msg(ui, p, "Customize your dock and choose whether to enable additional features.");
                    settings_switch(ui, p, show_next, "Show welcome screen when I open DesktopUI");
                });
            }
            ui.horizontal_wrapped(|ui| {
                if step > 0 && ui.button("Back").clicked() { step -= 1; }
                if step < 2 {
                    if ui.button("Next").clicked() { step += 1; }
                } else if ui.button("Finish").clicked() { done = true; }
                if ui.button("Open Settings").clicked() { open_settings = true; }
                if ui.button("Skip setup").clicked() { done = true; }
            });
            ui.ctx().data_mut(|d| d.insert_temp(id, step));
        });
    });
    WelcomeAction {
        done,
        open_settings,
        import_pins,
    }
}

pub(crate) fn open_whats_new_page(ctx: &Context) {
    ctx.data_mut(|d| d.insert_temp(Id::new(SettingsTab::Updates.id()), InfoPage::Fourth));
}

pub(crate) fn whats_new_window(ctx: &Context, settings: &Settings, light: bool) -> bool {
    let mut p = Palette::for_settings(light, !settings.classic_settings_ui);
    if !settings.high_contrast_settings {
        p = p.on_glass(ctx, light);
    }
    ctx.set_visuals(p.settings_visuals(light));
    let mut done = false;
    TopBottomPanel::bottom("whats-new-actions")
        .frame(
            Frame::none()
                .fill(if p.is_glass() { p.panel } else { p.tile })
                .inner_margin(14.0),
        )
        .show(ctx, |ui| {
            p.apply_settings(ui, light);
            ui.horizontal_wrapped(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add(
                            Button::new(
                                RichText::new("Continue to DesktopUI")
                                    .strong()
                                    .color(p.on_accent),
                            )
                            .fill(p.accent),
                        )
                        .clicked()
                    {
                        done = true;
                    }
                });
            });
        });
    CentralPanel::default()
        .frame(Frame::none().fill(p.panel).inner_margin(20.0))
        .show(ctx, |ui| {
            p.apply_settings(ui, light);
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        let (rect, _) = ui.allocate_exact_size(vec2(70.0, 70.0), Sense::hover());
                        settings_app_icon(ui.painter(), rect, light, settings.icon_shape);
                        ui.label(
                            RichText::new("What's new in DesktopUI")
                                .size(25.0)
                                .strong()
                                .color(p.text),
                        );
                        ui.label(
                            RichText::new(format!("Version {} · Beta", env!("CARGO_PKG_VERSION")))
                                .color(p.muted),
                        );
                    });
                    ui.add_space(10.0);
                    changelog_ui::installed_highlights(ui, p);
                });
        });
    done
}

fn about_tab(ui: &mut Ui, p: Palette, settings: &Settings, out: &mut Vec<Command>) {
    let page = section_navigation(
        ui,
        p,
        SettingsTab::About,
        catalog::ABOUT,
        settings_motion_enabled(settings),
    );
    match page {
        InfoPage::First => {
            settings_card(ui, p, "Application", |ui| {
                ui.horizontal_wrapped(|ui| {
                    let (rect, _) = ui.allocate_exact_size(vec2(48.0, 48.0), Sense::hover());
                    settings_app_icon(ui.painter(), rect, quick_light(p), IconShape::Native);
                    ui.vertical(|ui| {
                        ui.label(RichText::new("DesktopUI").size(23.0).strong().color(p.text));
                        ui.label(
                            RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION")))
                                .color(p.muted),
                        );
                    });
                });
                ui.separator();
                ui.label(format!(
                    "Build: {} · {}",
                    if cfg!(debug_assertions) {
                        "Debug"
                    } else {
                        "Release"
                    },
                    env!("DESKTOPUI_BUILD_REVISION")
                ));
                ui.label("Windows desktop enhancement");
                if ui.button("What's new").clicked() {
                    out.push(Command::ShowWhatsNew);
                }
                if !REPO.is_empty() {
                    ui.hyperlink_to("Source code", format!("https://github.com/{REPO}"));
                }
            });
        }
        InfoPage::Second => {
            settings_card(ui, p, "Device information", |ui| {
                match device_summary() {
                    None => {
                        ui.spinner();
                        ui.label("Reading device information…");
                        ui.ctx()
                            .request_repaint_after(std::time::Duration::from_millis(500));
                    }
                    Some(rows) if rows.is_empty() => {
                        msg(
                            ui,
                            p,
                            "Device information is unavailable. Open Windows About for details.",
                        );
                    }
                    Some(rows) => {
                        for (name, value) in rows {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new(name).strong().color(p.text));
                                ui.label(RichText::new(value).color(p.muted));
                            });
                            ui.separator();
                        }
                    }
                }
                if ui.button("More information…").clicked() {
                    out.push(Command::Uri("ms-settings:about"));
                }
            });
        }
        InfoPage::Fourth => safety_settings::support(ui, p),

        InfoPage::Fifth => settings_card(ui, p, "Privacy & Safety", |ui| {
            if ui.button("Open Privacy & Safety").clicked() {
                open_settings_link(ui.ctx(), SettingsTab::Privacy, ());
            }
            msg(
                ui,
                p,
                "Legal information and data controls are available in Privacy & Safety.",
            );
            ui.label("Independent project. Not affiliated with Apple or Microsoft.");
        }),
        _ => {}
    }
}

/// A compact settings group. The old embedded settings view can use the
/// same groups at its narrower width without maintaining duplicate controls.
fn control_center_settings(ui: &mut Ui, p: Palette, next: &mut Settings) {
    ui.label(
        RichText::new(SettingsTab::ControlCenter.label())
            .size(26.0)
            .strong()
            .color(p.text),
    );
    msg(
        ui,
        p,
        "Wi-Fi and Bluetooth remain available. Choose the other controls shown in the panel.",
    );
    settings_card(ui, p, "Quick controls", |ui| {
        resettable_switch(ui, p, &mut next.cc_airplane, true, "Airplane mode");
        resettable_switch(ui, p, &mut next.cc_night_light, true, "Night light");
        resettable_switch(ui, p, &mut next.cc_display, true, "Display brightness");
        resettable_switch(ui, p, &mut next.cc_sound, true, "Sound and audio output");
    });
    settings_card(ui, p, "Media", |ui| {
        resettable_detail_switch(
            ui,
            p,
            &mut next.cc_always_media,
            false,
            "Always show media controls",
            "When off, media still appears here whenever it isn't displayed in the dock.",
            None,
        );
    });
    settings_card(ui, p, "Appearance", |ui| {
        resettable_switch(
            ui,
            p,
            &mut next.control_center_blur,
            true,
            "Frosted glass for panels and windows",
        );
    });
}

fn settings_card(ui: &mut Ui, p: Palette, title: &str, body: impl FnOnce(&mut Ui)) {
    if !title.is_empty() {
        let response = ui.label(RichText::new(title).size(17.0).strong().color(p.text));
        safety_settings::anchor(ui, &response, title);
    }
    Frame::none()
        .fill(p.tile)
        .stroke(Stroke::new(1.0_f32, p.border))
        .rounding(10.0_f32)
        .inner_margin(if ui.available_width() < 350.0 {
            12.0_f32
        } else {
            15.0_f32
        })
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            body(ui);
        });
    ui.add_space(8.0);
}

fn settings_nav_row(ui: &mut Ui, p: Palette, label: &str, icon: NavIcon) -> bool {
    settings_nav_row_inner(ui, p, label, icon, false)
}

fn settings_nav_row_inner(
    ui: &mut Ui,
    p: Palette,
    label: &str,
    icon: NavIcon,
    grouped: bool,
) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 49.0), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), label));
    if response.hovered() {
        ui.painter().rect_filled(rect, 6.0, quick_hover(p));
    } else if !grouped {
        ui.painter().rect_filled(rect, 8.0, p.tile);
    }
    if !grouped {
        ui.painter()
            .rect_stroke(rect, 8.0, Stroke::new(1.0_f32, p.border));
    }
    let center = pos2(rect.left() + 25.0, rect.center().y);
    let tile = Rect::from_center_size(center, vec2(27.0, 27.0));
    if icon != NavIcon::UpdateCheck
        || !paint_themed_settings_icon(ui.painter(), tile.shrink(3.0), p, false)
    {
        glyph(ui.painter(), center, nav_glyph(icon), p.muted);
    }
    fitted(
        ui.painter(),
        Rect::from_min_max(
            pos2(rect.left() + 51.0, rect.top()),
            pos2(rect.right() - 30.0, rect.bottom()),
        ),
        label,
        14.5,
        p.text,
    );
    text(
        ui.painter(),
        pos2(rect.right() - 16.0, rect.center().y),
        Align2::CENTER_CENTER,
        "›",
        20.0,
        p.muted,
    );
    if response.has_focus() {
        focus_ring(ui.painter(), rect.shrink(1.0), 6.0, p);
    }
    let clicked = settings_activated(ui, &response);
    response.on_hover_cursor(CursorIcon::PointingHand);
    clicked
}

/// Contextual link or expandable settings row, with a wrapping subtitle.
fn settings_nav_detail_row(
    ui: &mut Ui,
    p: Palette,
    label: &str,
    detail: &str,
    icon: Icon,
    expanded: bool,
) -> bool {
    let width = ui.available_width().max(1.0);
    let left = if width >= 170.0 { 54.0 } else { 12.0 };
    let text_width = (width - left - 30.0).max(1.0);
    let title = ui.painter().layout(
        label.to_owned(),
        FontId::proportional(15.0),
        p.text,
        text_width,
    );
    let subtitle = ui.painter().layout(
        detail.to_owned(),
        FontId::proportional(12.5),
        p.muted,
        text_width,
    );
    let total = title.size().y + subtitle.size().y + 4.0;
    let (rect, response) =
        ui.allocate_exact_size(vec2(width, (total + 18.0).max(54.0)), Sense::click());
    response.widget_info(|| {
        WidgetInfo::labeled(
            WidgetType::Button,
            ui.is_enabled(),
            format!("{label}: {detail}"),
        )
    });
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, 8.0, if response.hovered() { p.panel } else { p.tile });
    painter.rect_stroke(
        rect,
        8.0,
        Stroke::new(1.0_f32, if expanded { p.accent } else { p.border }),
    );
    if left > 20.0 {
        let center = pos2(rect.left() + 25.0, rect.center().y);
        glyph(&painter, center, icon, p.muted);
    }
    let top = rect.center().y - total / 2.0;
    let second_top = top + title.size().y + 4.0;
    painter.galley(pos2(rect.left() + left, top), title, p.text);
    painter.galley(pos2(rect.left() + left, second_top), subtitle, p.muted);
    text(
        &painter,
        pos2(rect.right() - 16.0, rect.center().y),
        Align2::CENTER_CENTER,
        if expanded { "⌄" } else { "›" },
        20.0,
        p.muted,
    );
    if response.has_focus() {
        focus_ring(ui.painter(), rect, 8.0, p);
    }
    let clicked = settings_activated(ui, &response);
    response.on_hover_cursor(CursorIcon::PointingHand);
    clicked
}

/// Compact choice chips for theme, icon, motion and position selectors.
fn settings_chip(ui: &mut Ui, p: Palette, selected: bool, label: &str) -> bool {
    let response = ui.add(
        Button::new(RichText::new(label).color(if selected { p.accent } else { p.text }))
            .fill(if selected { p.tile } else { p.panel })
            .stroke(Stroke::new(
                1.0_f32,
                if selected { p.accent } else { p.border },
            )),
    );
    response.widget_info(|| {
        WidgetInfo::selected(WidgetType::RadioButton, ui.is_enabled(), selected, label)
    });
    settings_activated(ui, &response)
}

fn settings_chip_value<T: Copy + PartialEq>(
    ui: &mut Ui,
    p: Palette,
    value: &mut T,
    choice: T,
    label: &str,
) {
    if settings_chip(ui, p, *value == choice, label) {
        *value = choice;
    }
}

/// Full-row choices for options that need explanation, rather than bare radio buttons.
fn settings_choice<T: Copy + PartialEq>(
    ui: &mut Ui,
    p: Palette,
    value: &mut T,
    choice: T,
    label: &str,
    detail: &str,
) {
    let selected = *value == choice;
    let width = ui.available_width().max(1.0);
    let label_galley = ui.painter().layout(
        label.to_owned(),
        FontId::proportional(14.5),
        p.text,
        (width - 56.0).max(1.0),
    );
    let detail_galley = ui.painter().layout(
        detail.to_owned(),
        FontId::proportional(12.5),
        p.muted,
        (width - 56.0).max(1.0),
    );
    let height = (label_galley.size().y + detail_galley.size().y + 27.0).max(58.0);
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    response.widget_info(|| {
        WidgetInfo::selected(WidgetType::RadioButton, ui.is_enabled(), selected, label)
    });
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(
        rect,
        11.0,
        if response.hovered() { p.tile } else { p.panel },
    );
    painter.rect_stroke(
        rect,
        11.0,
        Stroke::new(
            1.0_f32,
            if selected || response.hovered() {
                p.accent
            } else {
                p.border
            },
        ),
    );
    let center = pos2(rect.left() + 20.0, rect.center().y);
    painter.circle_stroke(
        center,
        8.0,
        Stroke::new(1.5_f32, if selected { p.accent } else { p.muted }),
    );
    if selected {
        painter.circle_filled(center, 4.5, p.accent);
    }
    let top = rect.center().y - (label_galley.size().y + detail_galley.size().y + 5.0) / 2.0;
    let title_bottom = top + label_galley.size().y;
    painter.galley(pos2(rect.left() + 36.0, top), label_galley, p.text);
    painter.galley(
        pos2(rect.left() + 36.0, title_bottom + 5.0),
        detail_galley,
        p.muted,
    );
    if response.has_focus() {
        focus_ring(ui.painter(), rect, 11.0, p);
    }
    if settings_activated(ui, &response) {
        *value = choice;
    }
    response.on_hover_cursor(CursorIcon::PointingHand);
}

fn settings_motion_enabled(settings: &Settings) -> bool {
    settings.animations
        && !settings.reduced_motion
        && !settings.low_resource_mode
        && !(settings.follow_windows_motion
            && crate::platform::process_metrics::system_reduced_motion())
}

fn settings_activated(ui: &Ui, response: &Response) -> bool {
    ui.is_enabled()
        && (response.clicked()
            || (response.has_focus()
                && ui.input_mut(|input| {
                    input.consume_key(Modifiers::NONE, Key::Space)
                        || input.consume_key(Modifiers::NONE, Key::Enter)
                })))
}

fn settings_switch(ui: &mut Ui, p: Palette, value: &mut bool, label: &str) -> Response {
    settings_detail_switch(ui, p, value, label, "", None)
}

fn settings_detail_switch(
    ui: &mut Ui,
    p: Palette,
    value: &mut bool,
    label: &str,
    detail: &str,
    icon: Option<Icon>,
) -> Response {
    let width = ui.available_width().max(1.0);
    let icon = icon.filter(|_| width >= 220.0);
    let left = if icon.is_some() { 40.0 } else { 4.0 };
    let text_width = (width - left - 49.0).max(1.0);
    let color = if ui.is_enabled() { p.text } else { p.muted };
    let galley = ui.painter().layout(
        label.to_owned(),
        FontId::proportional(14.5),
        color,
        text_width,
    );
    let detail_galley = (!detail.is_empty()).then(|| {
        ui.painter().layout(
            detail.to_owned(),
            FontId::proportional(12.5),
            p.muted,
            text_width,
        )
    });
    let title_height = galley.size().y;
    let total_height = title_height + detail_galley.as_ref().map_or(0.0, |g| g.size().y + 5.0);
    let height = (total_height + 15.0).max(38.0);
    let (rect, mut response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    if settings_activated(ui, &response) {
        *value = !*value;
        response.mark_changed();
    }
    response
        .widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, ui.is_enabled(), *value, label));
    safety_settings::anchor(ui, &response, label);
    if response.hovered() && ui.is_enabled() {
        ui.painter().rect_filled(rect, 9.0, quick_hover(p));
    }
    let track =
        Rect::from_center_size(pos2(rect.right() - 20.0, rect.center().y), vec2(36.0, 20.0));
    let top = rect.center().y - total_height / 2.0;
    if let Some(icon) = icon {
        let center = pos2(rect.left() + 21.0, rect.center().y);
        glyph(ui.painter(), center, icon, p.muted);
    }
    ui.painter()
        .galley(pos2(rect.left() + left, top), galley, color);
    if let Some(detail) = detail_galley {
        ui.painter().galley(
            pos2(rect.left() + left, top + title_height + 5.0),
            detail,
            p.muted,
        );
    }
    let animated = ui.ctx().data_mut(|d| {
        d.get_temp::<bool>(Id::new("settings-motion-enabled"))
            .unwrap_or(true)
    });
    let fraction = if animated {
        ui.ctx().animate_bool(response.id, *value)
    } else if *value {
        1.0
    } else {
        0.0
    };
    let active = if *value {
        p.accent
    } else if p.is_glass() {
        // The white knob has to show on it whatever is behind the glass.
        Color32::from_black_alpha(if quick_light(p) { 110 } else { 95 })
    } else if quick_light(p) {
        Color32::from_rgb(107, 119, 137)
    } else {
        Color32::from_rgb(105, 117, 135)
    };
    ui.painter().rect_filled(
        track,
        10.0,
        if ui.is_enabled() {
            active
        } else {
            active.gamma_multiply(0.45)
        },
    );
    ui.painter().circle_filled(
        pos2(track.left() + 10.0 + 16.0 * fraction, track.center().y),
        7.5,
        if *value { p.on_accent } else { Color32::WHITE },
    );
    if response.has_focus() {
        focus_ring(ui.painter(), rect.shrink(1.0), 9.0, p);
    }
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(if detail.is_empty() {
            label.to_owned()
        } else {
            format!("{label}\n{detail}")
        })
}

// Defaults are immutable for the session and reset actions affect only the
// selected preference. The existing Apply path still validates and persists it.
fn factory_settings() -> &'static Settings {
    static DEFAULTS: std::sync::OnceLock<Settings> = std::sync::OnceLock::new();
    DEFAULTS.get_or_init(Settings::default)
}

/// "Reset" beside a setting, underlined while there is something to reset. It is
/// not disabled otherwise, because egui would fade the text into the glass.
fn reset_link(ui: &mut Ui, p: Palette, label: &str, changed: bool) -> bool {
    let (text, sense) = if changed {
        (
            RichText::new("Reset").color(p.text).underline(),
            Sense::click(),
        )
    } else {
        (RichText::new("Reset").color(p.muted), Sense::hover())
    };
    let reset = ui
        .add(Button::new(text).small().frame(false).sense(sense))
        .on_hover_text(if changed {
            format!("Reset {label} only")
        } else {
            format!("{label} is already at its default")
        });
    reset.widget_info(|| {
        WidgetInfo::labeled(
            WidgetType::Button,
            ui.is_enabled() && changed,
            format!("Reset {label}"),
        )
    });
    changed && reset.clicked()
}

fn resettable_switch(
    ui: &mut Ui,
    p: Palette,
    value: &mut bool,
    default: bool,
    label: &str,
) -> Response {
    resettable_detail_switch(ui, p, value, default, label, "", None)
}

fn resettable_detail_switch(
    ui: &mut Ui,
    p: Palette,
    value: &mut bool,
    default: bool,
    label: &str,
    detail: &str,
    icon: Option<Icon>,
) -> Response {
    let reset_button = |ui: &mut Ui, value: &mut bool, response: &mut Response| {
        if reset_link(ui, p, label, *value != default) {
            *value = default;
            response.mark_changed();
        }
    };
    if ui.available_width() < 200.0 {
        let mut response = settings_detail_switch(ui, p, value, label, detail, icon);
        reset_button(ui, value, &mut response);
        return response;
    }
    ui.horizontal(|ui| {
        let width = (ui.available_width() - 64.0).max(1.0);
        let mut response = ui
            .allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), |ui| {
                settings_detail_switch(ui, p, value, label, detail, icon)
            })
            .inner;
        reset_button(ui, value, &mut response);
        response
    })
    .inner
}

fn setting_heading<T: Copy + PartialEq>(
    ui: &mut Ui,
    p: Palette,
    value: &mut T,
    default: T,
    label: &str,
) {
    ui.horizontal_wrapped(|ui| {
        let response = ui.label(RichText::new(label).strong().color(p.text));
        safety_settings::anchor(ui, &response, label);
        if reset_link(ui, p, label, *value != default) {
            *value = default;
        }
    });
}

// Keep the four-category navigation, but let search find the actual
// destination rather than requiring the category's name.
fn settings_search_route(tab: SettingsTab, query: &str) -> bool {
    catalog::matches(tab, query)
}

fn route_settings_search(ctx: &Context, tab: SettingsTab, query: &str) {
    ctx.data_mut(|d| {
        let query_lower = query.to_ascii_lowercase();
        d.insert_temp(
            Id::new("dock-icons-topbar"),
            tab == SettingsTab::Appearance
                && ["topbar", "top bar", "menu bar", "battery percentage"]
                    .iter()
                    .any(|q| query_lower.contains(*q)),
        );

        d.insert_temp(
            Id::new(SettingsTab::System.id()),
            if tab == SettingsTab::System {
                catalog::destination(tab, catalog::GENERAL, query)
            } else {
                GeneralPage::Home
            },
        );
        d.insert_temp(
            Id::new(SettingsTab::Appearance.id()),
            if tab == SettingsTab::Appearance {
                catalog::destination(tab, catalog::DESKTOP, query)
            } else {
                DesktopPage::Home
            },
        );
        d.insert_temp(
            Id::new(SettingsTab::Updates.id()),
            if tab == SettingsTab::Updates {
                catalog::destination(tab, catalog::UPDATES, query)
            } else {
                InfoPage::Home
            },
        );
        d.insert_temp(
            Id::new(SettingsTab::About.id()),
            if tab == SettingsTab::About {
                catalog::destination(tab, catalog::ABOUT, query)
            } else {
                InfoPage::Home
            },
        );
    });
}

/// Native settings viewport: reuse the original section renderers and commands.
#[allow(clippy::too_many_arguments)]
pub(crate) fn settings_window(
    ctx: &Context,
    settings: &Settings,
    light: bool,
    monitors: usize,
    startup: bool,
    notice: Option<&str>,
    update: &UpdateStatus,
    tab: &mut SettingsTab,
    out: &mut Vec<Command>,
) {
    let modern = !settings.classic_settings_ui;
    let mut p = Palette::for_settings(light, modern);
    if settings.high_contrast_settings {
        p = p.high_contrast(light);
    } else {
        p = p.on_glass(ctx, light);
    }
    if let Some(destination) = take_settings_link(ctx) {
        *tab = destination;
    }
    // Popups and child widgets must inherit the same base theme.
    ctx.set_visuals(p.settings_visuals(light));
    ctx.data_mut(|d| {
        d.insert_temp(
            Id::new("settings-motion-enabled"),
            settings_motion_enabled(settings),
        )
    });
    let mut next = settings.clone();
    let sidebar = if settings.high_contrast_settings || p.is_glass() {
        p.panel
    } else if modern {
        if light {
            Color32::from_rgb(237, 239, 242)
        } else {
            Color32::from_rgb(27, 29, 33)
        }
    } else if light {
        Color32::from_rgb(233, 233, 235)
    } else {
        Color32::from_rgb(37, 37, 39)
    };
    let background = p.panel;
    // Custom window chrome replaces the native Windows caption buttons.
    TopBottomPanel::top("settings-titlebar")
        .exact_height(42.0)
        .frame(Frame::none().fill(sidebar))
        .show(ctx, |ui| {
            p.apply_settings(ui, light);
            let rect = ui.max_rect();
            let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            let drag_rect = Rect::from_min_max(pos2(rect.left() + 88.0, rect.top()), rect.max);
            let drag = ui.interact(
                drag_rect,
                Id::new("settings-title-drag"),
                Sense::click_and_drag(),
            );
            if drag.double_clicked() {
                ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
            } else if drag.drag_started() {
                ctx.send_viewport_cmd(ViewportCommand::StartDrag);
            }
            let buttons = [
                ("close", "Close Settings", Color32::from_rgb(255, 95, 87)),
                (
                    "minimize",
                    "Minimize Settings",
                    Color32::from_rgb(254, 188, 46),
                ),
                (
                    "maximize",
                    if maximized {
                        "Restore Settings"
                    } else {
                        "Maximize Settings"
                    },
                    Color32::from_rgb(40, 200, 64),
                ),
            ];
            for (index, (id, hint, color)) in buttons.into_iter().enumerate() {
                let center = pos2(rect.left() + 20.0 + index as f32 * 23.0, rect.center().y);
                let hit = Rect::from_center_size(center, vec2(22.0, 28.0));
                let response =
                    ui.interact(hit, Id::new(("settings-window-button", id)), Sense::click());
                response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, hint));
                let hovered = response.hovered();
                let amount = if settings_motion_enabled(settings) {
                    ctx.animate_bool(response.id, hovered)
                } else if hovered {
                    1.0
                } else {
                    0.0
                };
                let radius = 7.0 + amount * 0.75;
                ui.painter().circle_filled(center, radius, color);
                window_button_glyph(ui.painter(), center, radius, id, maximized);
                if response.has_focus() {
                    ui.painter().circle_stroke(
                        center,
                        radius + 2.5,
                        Stroke::new(1.0_f32, p.accent),
                    );
                }
                if settings_activated(ui, &response) {
                    match id {
                        "close" => ctx.send_viewport_cmd(ViewportCommand::Close),
                        "minimize" => ctx.send_viewport_cmd(ViewportCommand::Minimized(true)),
                        _ => ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized)),
                    }
                }
                response.on_hover_text(hint);
            }
            text(
                ui.painter(),
                rect.center(),
                Align2::CENTER_CENTER,
                "DesktopUI Settings",
                13.0,
                p.muted,
            );
            // This label reflects the application's overall beta status,
            // independent of the user's selected update channel.
            let beta = Rect::from_center_size(
                pos2(rect.right() - 44.0, rect.center().y),
                vec2(58.0, 23.0),
            );
            let (beta_fill, beta_border, beta_text) = if light {
                (
                    Color32::from_rgb(255, 243, 214),
                    Color32::from_rgb(230, 192, 114),
                    Color32::from_rgb(133, 79, 15),
                )
            } else {
                (
                    Color32::from_rgb(62, 45, 25),
                    Color32::from_rgb(125, 87, 39),
                    Color32::from_rgb(255, 203, 116),
                )
            };
            ui.painter().rect_filled(beta, 11.5, beta_fill);
            ui.painter()
                .rect_stroke(beta, 11.5, Stroke::new(1.0_f32, beta_border));
            text(
                ui.painter(),
                beta.center(),
                Align2::CENTER_CENTER,
                "BETA",
                11.0,
                beta_text,
            );
            ui.painter().line_segment(
                [rect.left_bottom(), rect.right_bottom()],
                Stroke::new(1.0_f32, p.border),
            );
        });
    let compact = ctx.input(|i| i.screen_rect().width()) < 720.0;
    if compact {
        TopBottomPanel::top("settings-compact-navigation")
            .frame(Frame::none().fill(sidebar).inner_margin(10.0))
            .show(ctx, |ui| {
                p.apply_settings(ui, light);
                let query = String::new();
                ui.horizontal_wrapped(|ui| {
                    for t in SettingsTab::ALL {
                        if settings_search_route(t, &query)
                            && ui
                                .selectable_label(*tab == t, catalog::result_label(t, &query))
                                .on_hover_text(format!("{}: {}", t.label(), t.description()))
                                .clicked()
                        {
                            *tab = t;
                            route_settings_search(ctx, t, &query);
                        }
                    }
                });
            });
    } else {
        SidePanel::left("settings-navigation")
            .exact_width(if modern { 204.0 } else { 244.0 })
            .resizable(false)
            .frame(Frame::none().fill(sidebar).inner_margin(16.0))
            .show(ctx, |ui| {
                p.apply_settings(ui, light);
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::hover());
                    settings_app_icon(ui.painter(), r, light, IconShape::Native);
                    ui.label(RichText::new("Settings").size(20.0).strong().color(p.text));
                });
                ui.add_space(10.0);
                let query = String::new();
                let nav_height = (ui.available_height() - 54.0).max(40.0);
                ScrollArea::vertical()
                    .id_salt("settings-navigation-scroll")
                    .max_height(nav_height)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for t in SettingsTab::ALL {
                            if !settings_search_route(t, &query) {
                                continue;
                            }
                            let result_label = catalog::result_label(t, &query);
                            let (rect, response) = ui.allocate_exact_size(
                                vec2(ui.available_width(), if modern { 42.0 } else { 54.0 }),
                                Sense::click(),
                            );
                            response.widget_info(|| {
                                WidgetInfo::labeled(
                                    WidgetType::Button,
                                    true,
                                    if result_label == t.label() {
                                        format!("{}: {}", t.label(), t.description())
                                    } else {
                                        format!("{}: {}", t.label(), result_label)
                                    },
                                )
                            });
                            if settings_activated(ui, &response) {
                                *tab = t;
                                route_settings_search(ctx, t, &query);
                            }
                            let selected = *tab == t;
                            let amount = if settings_motion_enabled(settings) {
                                ctx.animate_bool(response.id.with("selected"), selected)
                            } else if selected {
                                1.0
                            } else {
                                0.0
                            };
                            let hover = if settings_motion_enabled(settings) {
                                ctx.animate_bool(response.id.with("hover"), response.hovered())
                            } else if response.hovered() {
                                1.0
                            } else {
                                0.0
                            };
                            let fill = |c: Color32, alpha: f32| {
                                Color32::from_rgba_unmultiplied(
                                    c.r(),
                                    c.g(),
                                    c.b(),
                                    (alpha.clamp(0.0, 1.0) * 255.0) as u8,
                                )
                            };
                            ui.painter().rect_filled(
                                rect,
                                9.0,
                                fill(
                                    p.accent,
                                    0.06 * hover
                                        + if modern { 0.10 * amount } else { 0.85 * amount },
                                ),
                            );
                            if modern && selected {
                                ui.painter().rect_filled(
                                    Rect::from_min_size(
                                        pos2(rect.left(), rect.top() + 10.0),
                                        vec2(3.0, rect.height() - 20.0),
                                    ),
                                    2.0,
                                    p.accent,
                                );
                            }
                            let icon = match t {
                                SettingsTab::System => Icon::Gear,
                                SettingsTab::Appearance => Icon::Sliders,
                                SettingsTab::Updates => Icon::Refresh,
                                SettingsTab::About => Icon::Gear,
                                SettingsTab::ControlCenter => Icon::Sliders,
                                SettingsTab::Privacy => Icon::Shield,
                                SettingsTab::Issues => Icon::Clipboard,
                            };
                            let center = pos2(rect.left() + 19.0, rect.center().y);
                            let icon_color = match t {
                                SettingsTab::Appearance => Color32::from_rgb(106, 92, 201),
                                SettingsTab::Updates => Color32::from_rgb(45, 128, 222),
                                _ => Color32::from_rgb(119, 123, 132),
                            };
                            let (key, artwork) = tab_artwork(t, p);
                            let icon_rect = Rect::from_center_size(center, vec2(23.0, 23.0));
                            let painted =
                                paint_embedded_icon(ui.painter(), icon_rect, key, artwork);
                            if !painted {
                                ui.painter().rect_filled(icon_rect, 6.0, icon_color);
                                glyph(ui.painter(), center, icon, Color32::WHITE);
                            }
                            fitted(
                                ui.painter(),
                                Rect::from_min_max(
                                    pos2(rect.left() + 46.0, rect.top()),
                                    pos2(rect.right() - 8.0, rect.bottom()),
                                ),
                                result_label,
                                14.0,
                                if selected && !modern {
                                    p.on_accent
                                } else {
                                    p.text
                                },
                            );
                            if response.has_focus() {
                                ui.painter()
                                    .rect_stroke(rect, 9.0, Stroke::new(1.0_f32, p.accent));
                            }
                            response.on_hover_text(if result_label == t.label() {
                                t.description().to_owned()
                            } else {
                                format!("{} → {}", t.label(), result_label)
                            });
                            ui.add_space(1.0);
                        }
                    });
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    ui.label(
                        RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION")))
                            .small()
                            .color(p.muted),
                    );
                });
            });
    }
    let transition_id = Id::new("settings-page-transition");
    let now = ctx.input(|i| i.time);
    let started = ctx.data_mut(|d| {
        let (previous, started) = d
            .get_temp::<(SettingsTab, f64)>(transition_id)
            .unwrap_or((*tab, now));
        let started = if previous != *tab { now } else { started };
        d.insert_temp(transition_id, (*tab, started));
        started
    });
    let progress = if settings.animations && !settings.reduced_motion && !settings.low_resource_mode
    {
        ((now - started) / (0.18 / settings.animation_profile.speed() as f64)).clamp(0.0, 1.0)
            as f32
    } else {
        1.0
    };
    if progress < 1.0 {
        ctx.request_repaint();
    }
    if let Some(message) = notice {
        TopBottomPanel::bottom("settings-feedback")
            .frame(
                Frame::none()
                    .fill(if p.is_glass() { p.panel } else { p.tile })
                    .inner_margin(12.0),
            )
            .show(ctx, |ui| {
                p.apply_settings(ui, light);
                let failed =
                    message.starts_with("Failed") || message.to_lowercase().contains("failed");
                ui.label(RichText::new(message).color(if failed { p.danger } else { p.accent }));
                if failed {
                    show_error_suggestion(ui, p, message);
                }
            });
    }
    CentralPanel::default()
        .frame(
            Frame::none()
                .fill(background)
                .inner_margin(if compact { 12.0 } else { 24.0 }),
        )
        .show(ctx, |ui| {
            p.apply_settings(ui, light);
            ui.spacing_mut().item_spacing = vec2(8.0, 9.0);
            ui.spacing_mut().button_padding = vec2(12.0, 6.0);
            if let Some(seconds) = release_safety_state(ui.ctx()).preview_seconds {
                settings_card(ui, p, "Keep this desktop layout?", |ui| {
                    ui.label(format!("Automatically reverts in {seconds} seconds."));
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Keep changes").clicked() {
                            out.push(Command::KeepDesktopPreview);
                        }
                        if ui.button("Revert now").clicked() {
                            out.push(Command::RevertDesktopPreview);
                        }
                        if ui.button("Restore Windows desktop").clicked() {
                            out.push(Command::Restore);
                        }
                    });
                });
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(250));
            }
            safety_settings::search(ui, p, tab);
            ScrollArea::vertical()
                .id_salt(("settings-window-scroll", *tab))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    if release_safety_state(ui.ctx()).preview_seconds.is_some() {
                        ui.disable();
                    }
                    if modern {
                        ui.set_opacity(0.65 + 0.35 * progress);
                    } else {
                        ui.add_space(8.0 * (1.0 - progress).powi(2));
                    }
                    match *tab {
                        SettingsTab::System => system_tab(ui, p, &mut next, startup, out),
                        SettingsTab::About => about_tab(ui, p, &next, out),
                        SettingsTab::Appearance => appearance_tab(ui, p, &mut next, monitors, out),
                        SettingsTab::Updates => updates_ui(ui, p, &mut next, update, out),
                        SettingsTab::ControlCenter => control_center_settings(ui, p, &mut next),
                        SettingsTab::Privacy => safety_settings::show(ui, p, &mut next, out),
                        SettingsTab::Issues => safety_settings::issues(ui, p),
                    }
                });
        });
    if next != *settings {
        out.push(Command::Apply(next));
    }
}

#[allow(clippy::too_many_arguments)]
pub fn preferences(
    ui: &mut Ui,
    rect: Rect,
    settings: &Settings,
    light: bool,
    monitors: usize,
    startup: bool,
    notice: Option<&str>,
    update: &UpdateStatus,
    out: &mut Vec<Command>,
) {
    let mut p = Palette::for_settings(light, !settings.classic_settings_ui);
    if settings.high_contrast_settings {
        p = p.high_contrast(light);
    } else {
        p = p.on_glass(ui.ctx(), light);
    }
    p.paint_shell(ui.painter(), rect);
    let mut next = settings.clone();
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(rect.shrink(17.0))
            .layout(Layout::top_down(Align::Min)),
    );
    child.set_clip_rect(ui.clip_rect().intersect(rect.shrink(10.0)));
    p.apply_settings(&mut child, light);
    child.ctx().data_mut(|d| {
        d.insert_temp(
            Id::new("settings-motion-enabled"),
            settings_motion_enabled(settings),
        )
    });
    child.spacing_mut().item_spacing = vec2(7.0, 8.0);
    child.spacing_mut().button_padding = vec2(9.0, 5.0);

    child.horizontal(|ui| {
        if ui.button("‹ Back").clicked() {
            out.push(Command::Quick);
        }
        ui.label(RichText::new("DesktopUI settings").size(20.0).color(p.text));
    });
    child.add_space(2.0);

    let tab_id = Id::new("desktopui_settings_tab");
    let mut tab = child
        .ctx()
        .data_mut(|d| d.get_temp::<SettingsTab>(tab_id).unwrap_or_default());
    if let Some(destination) = take_settings_link(child.ctx()) {
        tab = destination;
    }
    let tab_w = (child.available_width() - 24.0) / 2.0;
    child.horizontal_wrapped(|ui| {
        for t in SettingsTab::ALL {
            let chosen = tab == t;
            let button = Button::new(RichText::new(t.label()).strong().color(if chosen {
                p.on_accent
            } else {
                p.text
            }))
            .fill(if chosen { p.accent } else { p.tile });
            if ui.add_sized([tab_w, 32.0], button).clicked() {
                tab = t;
                ui.ctx().data_mut(|d| {
                    d.insert_temp(Id::new(SettingsTab::System.id()), GeneralPage::Home);
                    d.insert_temp(Id::new(SettingsTab::Appearance.id()), DesktopPage::Home);
                    d.insert_temp(Id::new(SettingsTab::Updates.id()), InfoPage::Home);
                    d.insert_temp(Id::new(SettingsTab::About.id()), InfoPage::Home);
                });
            }
        }
    });
    child.ctx().data_mut(|d| d.insert_temp(tab_id, tab));
    child.add_space(3.0);

    safety_settings::search(&mut child, p, &mut tab);
    let height = (rect.bottom() - child.cursor().top() - 38.0).max(45.0);
    ScrollArea::vertical()
        .id_salt(("preferences-scroll", tab))
        .max_height(height)
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            ui.set_min_width(ui.available_width());
            if let Some(s) = notice {
                ui.label(RichText::new(s).small().color(p.accent));
                show_error_suggestion(ui, p, s);
            }
            match tab {
                SettingsTab::System => system_tab(ui, p, &mut next, startup, out),
                SettingsTab::About => about_tab(ui, p, &next, out),
                SettingsTab::Appearance => appearance_tab(ui, p, &mut next, monitors, out),
                SettingsTab::Updates => updates_ui(ui, p, &mut next, update, out),
                SettingsTab::ControlCenter => control_center_settings(ui, p, &mut next),
                SettingsTab::Privacy => safety_settings::show(ui, p, &mut next, out),
                SettingsTab::Issues => safety_settings::issues(ui, p),
            }
        });
    child.ctx().data_mut(|d| d.insert_temp(tab_id, tab));
    if next != *settings {
        out.push(Command::Apply(next));
    }
    child.add_space(6.0);
    child.label(
        RichText::new("Changes save automatically")
            .size(11.0)
            .color(p.muted),
    );
}

// ---------------------------------------------------------------------------
// Shared panel scaffolding
// ---------------------------------------------------------------------------

/// Shared shell for the drill-down panels.
/// Lets a panel be dragged by its background. Call before drawing the panel, so
/// every control in it stays on top. The Control Center has no scrolling content
/// and moves from any empty spot; other pages move by their title row.
pub(crate) fn panel_grab(ui: &mut Ui, rect: Rect, anywhere: bool) -> Response {
    let title = Rect::from_min_size(rect.min, vec2(rect.width(), PANEL_PAD + 34.0));
    let area = if anywhere { rect } else { title };
    // Click and drag: a drag then only starts once the pointer really moves.
    let grab = ui.interact(area, Id::new("panel-grab"), Sense::click_and_drag());
    if grab.dragged() {
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    } else if grab.hover_pos().is_some_and(|p| title.contains(p)) {
        ui.ctx().set_cursor_icon(CursorIcon::Grab);
    }
    grab
}

fn panel(ui: &mut Ui, rect: Rect, light: bool) -> (Ui, Palette) {
    let p = Palette::new(light).on_glass(ui.ctx(), light);
    p.paint_shell(ui.painter(), rect);
    let mut inner = ui.new_child(
        UiBuilder::new()
            .max_rect(rect.shrink(PANEL_PAD))
            .layout(Layout::top_down(Align::Min)),
    );
    inner.set_clip_rect(ui.clip_rect().intersect(rect.shrink(5.0)));
    p.apply(&mut inner);
    inner.spacing_mut().item_spacing = vec2(8.0, 8.0);
    inner.spacing_mut().button_padding = vec2(10.0, 6.0);
    (inner, p)
}

/// A page's title. Selectable text would keep the panel from being dragged by it.
fn panel_title(ui: &mut Ui, p: Palette, title: &str, size: f32) {
    let text = RichText::new(title).size(size).strong().color(p.text);
    ui.add(Label::new(text).selectable(false));
}

fn header(ui: &mut Ui, p: Palette, title: &str, out: &mut Vec<Command>) {
    ui.horizontal(|ui| {
        if ui
            .add_sized([33.0, 31.0], Button::new("‹"))
            .on_hover_text("Back to Control center")
            .clicked()
        {
            out.push(Command::Quick);
        }
        panel_title(ui, p, title, 19.0);
    });
}

fn error_suggestion(message: &str) -> Option<std::borrow::Cow<'static, str>> {
    let m = message.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| m.contains(word));
    if has(&[
        "checksum",
        "sha-256",
        "digest",
        "installer size",
        "size mismatch",
        "installer larger",
        "installer smaller",
        "truncated",
    ]) {
        Some("Do not run the installer. Check for updates again; if the problem persists, report the release to DesktopUI support.".into())
    } else if has(&[
        "404",
        "no public",
        "no stable",
        "no matching windows installer",
    ]) {
        Some("Check the selected update channel. If this is a new release, wait for its Windows installer and checksums to finish publishing.".into())
    } else if has(&["download cancelled"]) {
        Some(
            "Nothing was installed. Check for updates when you are ready to download again.".into(),
        )
    } else if has(&["403", "429", "rate limit"]) {
        Some("GitHub may be limiting requests. Wait a few minutes, then check again.".into())
    } else if has(&[
        "timed out",
        "timeout",
        "connection",
        "network",
        "error sending request",
        "dns",
    ]) {
        Some("Check your internet connection and try again. If using a proxy, verify that it allows GitHub downloads.".into())
    } else if has(&[
        "access denied",
        "permission denied",
        "os error 5",
        "failed to save",
        "disk full",
    ]) {
        Some("Close other DesktopUI instances and check available disk space and access to the installation or preferences folder.".into())
    } else if has(&["taskbar", "explorer"]) && has(&["fail", "error", "could not", "unable"]) {
        Some(format!("Switch to Floating mode and use Restore taskbar in {}. Keep recovery files intact.", catalog::location(SettingsTab::System, catalog::GENERAL, GeneralPage::Taskbar)).into())
    } else if has(&["brightness", "bluetooth", "wi-fi", "radio", "audio"])
        && has(&["fail", "unavailable", "not available", "unable"])
    {
        Some("Try the equivalent control in Windows Settings and check your device is connected and supported.".into())
    } else if has(&["setup cancelled", "installer", "installation failed"]) {
        Some("Close any open DesktopUI installer, then check for updates again and follow the setup prompts.".into())
    } else if has(&["failed", "couldn't", "could not", "unable", "error"]) {
        Some(format!("Try the action again. If it still fails, use {} and include the error shown above.", catalog::location(SettingsTab::About, catalog::ABOUT, InfoPage::Fourth)).into())
    } else {
        None
    }
}

fn show_error_suggestion(ui: &mut Ui, p: Palette, message: &str) {
    if let Some(suggestion) = error_suggestion(message) {
        ui.label(RichText::new("What to try").strong().color(p.text));
        msg(ui, p, &suggestion);
    }
}

fn msg(ui: &mut Ui, p: Palette, message: &str) {
    ui.label(RichText::new(message).size(12.0).color(p.muted));
}

fn section(ui: &mut Ui, p: Palette, text: &str) {
    ui.label(RichText::new(text).size(13.0).strong().color(p.text));
}

/// Allocate a fixed scroll viewport once; rows and status text never expand
/// the native flyout. Returns a separate clipped `Ui` for the footer.
fn scroll_body(
    ui: &mut Ui,
    bounds: Rect,
    footer_h: f32,
    id: &'static str,
    contents: impl FnOnce(&mut Ui),
) -> Ui {
    let top = ui.cursor().top().min(bounds.bottom());
    let foot_top = (bounds.bottom() - footer_h).max(top);
    let body = Rect::from_min_max(pos2(bounds.left(), top), pos2(bounds.right(), foot_top));
    if body.height() > 0.0 {
        let mut body_ui = sub_ui(ui, body);
        ScrollArea::vertical()
            .id_salt(id)
            .max_height(body.height())
            .auto_shrink([false, false])
            .show(&mut body_ui, |ui| {
                ui.set_min_width(ui.available_width());
                contents(ui);
            });
    }
    sub_ui(
        ui,
        Rect::from_min_max(pos2(bounds.left(), foot_top), bounds.max),
    )
}

/// The three clipped regions of one list row.
struct RowRects {
    row: Rect,
    label: Rect,
    action: Rect,
}

/// Stable per-row bounds, or `None` when the row is scrolled out of view.
/// Do not replace a ScrollArea's clip rectangle.
fn row_rects(ui: &mut Ui, height: f32, action_w: f32) -> Option<RowRects> {
    let (r, _) =
        ui.allocate_exact_size(vec2(ui.available_width().max(1.0), height), Sense::hover());
    if !ui.is_rect_visible(r) {
        return None;
    }
    let action_w = action_w.min((r.width() * 0.4).max(32.0));
    let action = Rect::from_center_size(
        pos2(r.right() - action_w / 2.0 - 3.0, r.center().y),
        vec2(action_w, 28.0),
    );
    let label = Rect::from_min_max(
        pos2(r.left() + 36.0, r.top()),
        pos2((action.left() - 5.0).max(r.left() + 36.0), r.bottom()),
    );
    Some(RowRects {
        row: r,
        label,
        action,
    })
}

fn scan_status(ui: &mut Ui, p: Palette, busy: bool, message: Option<&str>, default: &str) {
    if !busy && message.is_none() {
        return;
    }
    ui.horizontal_top(|ui| {
        if busy {
            ui.spinner();
        }
        ui.add(
            Label::new(
                RichText::new(message.unwrap_or(default))
                    .size(12.0)
                    .color(p.muted),
            )
            .wrap(),
        );
    });
}

/// Header strip shared by the Wi-Fi and Bluetooth pages: radio toggle + scan.
struct RadioHeader<'a> {
    label: &'a str,
    state: Option<bool>,
    busy: bool,
    scan_label: &'a str,
    toggle: fn(bool) -> Command,
    scan: Command,
}

fn network_header(ui: &mut Ui, p: Palette, h: RadioHeader<'_>, out: &mut Vec<Command>) {
    ui.horizontal_wrapped(|ui| {
        let mut on = h.state.unwrap_or(false);
        let toggled = ui
            .add_enabled(
                h.state.is_some() && !h.busy,
                Checkbox::new(&mut on, h.label),
            )
            .changed();
        if toggled {
            out.push((h.toggle)(on));
        }
        if ui
            .add_enabled(!h.busy && h.state != Some(false), Button::new(h.scan_label))
            .clicked()
        {
            out.push(h.scan);
        }
        if h.state.is_none() {
            msg(ui, p, "Radio unavailable");
        }
    });
    ui.separator();
}

// ---------------------------------------------------------------------------
// Wi-Fi
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
pub fn wifi_panel(
    ui: &mut Ui,
    rect: Rect,
    light: bool,
    radios: &RadioSnapshot,
    list: &WifiList,
    input: &mut PanelInput,
    out: &mut Vec<Command>,
) {
    let (mut ui, p) = panel(ui, rect, light);
    let bounds = rect.shrink(PANEL_PAD);
    header(&mut ui, p, "Wi-Fi", out);
    network_header(
        &mut ui,
        p,
        RadioHeader {
            label: "Wi-Fi",
            state: radios.wifi,
            busy: list.busy,
            scan_label: "Refresh",
            toggle: Command::Wifi,
            scan: Command::WifiScan,
        },
        out,
    );
    let privacy = list
        .message
        .as_deref()
        .is_some_and(|s| s.to_lowercase().contains("location"));
    let mut footer = scroll_body(
        &mut ui,
        bounds,
        if privacy { 60.0 } else { 33.0 },
        "wifi-scroll-v4",
        |ui| {
            scan_status(
                ui,
                p,
                list.busy,
                list.message.as_deref(),
                "Looking for networks…",
            );
            if let Some(n) = input.wifi_choice.clone() {
                wifi_choice_card(ui, p, &n, list.busy, input, out);
            }
            if radios.wifi == Some(false) {
                msg(ui, p, "Wi-Fi is off. Turn it on to discover networks.");
                return;
            }
            if list.networks.is_empty() && !list.busy {
                msg(ui, p, "No networks found. Refresh to scan again.");
            }
            for n in &list.networks {
                wifi_row(ui, p, n, list.busy, input, out);
            }
        },
    );
    footer.separator();
    if footer.small_button("More network settings").clicked() {
        out.push(Command::Uri(uri::WIFI));
    }
    if privacy && footer.small_button("Location privacy settings").clicked() {
        out.push(Command::Uri(uri::LOCATION_PRIVACY));
    }
}

/// Connect / forget card for the network the user picked.
fn wifi_choice_card(
    ui: &mut Ui,
    p: Palette,
    n: &WifiNetwork,
    busy: bool,
    input: &mut PanelInput,
    out: &mut Vec<Command>,
) {
    if input.scroll_to_wifi_choice {
        ui.scroll_to_cursor(Some(Align::TOP));
        input.scroll_to_wifi_choice = false;
    }
    section(ui, p, &n.name);
    msg(ui, p, n.security.label());
    let needs_password = n.security != WifiSecurity::Open && n.profile.is_none();
    if needs_password {
        ui.label("Network security key");
        ui.add(
            TextEdit::singleline(&mut *input.password)
                .password(true)
                .hint_text(RichText::new("Enter password").color(p.muted))
                .desired_width(ui.available_width()),
        );
    }
    if n.profile.is_none() {
        ui.checkbox(&mut input.auto_connect, "Connect automatically");
    }
    ui.horizontal_wrapped(|ui| {
        let enabled = !busy && (!needs_password || !input.password.is_empty());
        let connect = Button::new(RichText::new("Connect").color(p.on_accent)).fill(p.accent);
        if ui.add_enabled(enabled, connect).clicked() {
            let password = needs_password
                .then(|| WifiPassword(Zeroizing::new(std::mem::take(&mut *input.password))));
            out.push(Command::WifiConnect {
                network: n.clone(),
                password,
                auto: input.auto_connect,
            });
            input.clear_sensitive();
        }
        if ui.button("Cancel").clicked() {
            input.clear_sensitive();
        }
    });
    if let Some(profile) = n.profile.clone() {
        if input.confirm_forget {
            msg(
                ui,
                p,
                "Remove the saved password and connection preferences?",
            );
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(!busy, Button::new("Forget network"))
                    .clicked()
                {
                    out.push(Command::WifiForget {
                        interface: n.interface,
                        profile,
                    });
                    input.clear_sensitive();
                }
                if ui.button("Keep").clicked() {
                    input.confirm_forget = false;
                }
            });
        } else if ui.small_button("Forget saved network…").clicked() {
            input.confirm_forget = true;
        }
    }
    ui.separator();
}

fn wifi_row(
    ui: &mut Ui,
    p: Palette,
    n: &WifiNetwork,
    busy: bool,
    input: &mut PanelInput,
    out: &mut Vec<Command>,
) {
    ui.push_id((n.interface, &n.ssid, n.security.label()), |ui| {
        let Some(RowRects {
            row: r,
            label,
            action,
        }) = row_rects(ui, 49.0, 96.0)
        else {
            return;
        };
        let mut row = sub_ui(ui, r);
        if n.connected {
            row.painter().rect_filled(r, 6.0, p.tile);
        }
        glyph(
            row.painter(),
            pos2(r.left() + 17.0, r.center().y),
            Icon::Wifi,
            if n.connected { p.accent } else { p.text },
        );
        let detail = if n.connected {
            format!("Connected · {}%", n.signal)
        } else {
            let saved = if n.profile.is_some() { " · Saved" } else { "" };
            format!("{} · {}%{saved}", n.security.label(), n.signal)
        };
        fitted(row.painter(), line_rect(label, -8.0), &n.name, 14.0, p.text);
        fitted(row.painter(), line_rect(label, 9.0), &detail, 11.0, p.muted);
        row.interact(
            label,
            Id::new(("network-name", n.interface, &n.ssid)),
            Sense::hover(),
        )
        .on_hover_text(format!("{}\n{detail}", n.name));

        if n.connected {
            if row.put(action, Button::new("Disconnect")).clicked() && !busy {
                out.push(Command::WifiDisconnect(n.interface));
            }
        } else if n.connectable && (n.profile.is_some() || n.security.can_create_profile()) {
            if row.put(action, Button::new("Connect")).clicked() && !busy {
                input.clear_sensitive();
                input.wifi_choice = Some(n.clone());
                input.auto_connect = true;
                input.scroll_to_wifi_choice = true;
            }
        } else {
            fitted(row.painter(), action, "Setup required", 10.5, p.muted);
        }
    });
}

// ---------------------------------------------------------------------------
// Bluetooth
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
pub fn bluetooth_panel(
    ui: &mut Ui,
    rect: Rect,
    light: bool,
    radios: &RadioSnapshot,
    list: &BluetoothList,
    input: &mut PanelInput,
    out: &mut Vec<Command>,
) {
    let (mut ui, p) = panel(ui, rect, light);
    let bounds = rect.shrink(PANEL_PAD);
    header(&mut ui, p, "Bluetooth", out);
    network_header(
        &mut ui,
        p,
        RadioHeader {
            label: "Bluetooth",
            state: radios.bluetooth,
            busy: list.busy,
            scan_label: "Find devices",
            toggle: Command::Bluetooth,
            scan: Command::BluetoothScan,
        },
        out,
    );
    let mut footer = scroll_body(&mut ui, bounds, 47.0, "bluetooth-scroll-v4", |ui| {
        scan_status(
            ui,
            p,
            list.busy,
            list.message.as_deref(),
            "Looking for nearby devices…",
        );
        if let Some(id) = input.confirm_remove.clone() {
            bluetooth_remove_card(ui, p, list, id, input, out);
        }
        if radios.bluetooth == Some(false) {
            msg(ui, p, "Bluetooth is off.");
            return;
        }
        for paired in [true, false] {
            section(
                ui,
                p,
                if paired {
                    "Your devices"
                } else {
                    "Nearby devices"
                },
            );
            let mut found = false;
            for d in list.devices.iter().filter(|d| d.paired == paired) {
                found = true;
                bluetooth_row(ui, p, d, list.busy, input, out);
            }
            if !found {
                msg(
                    ui,
                    p,
                    if paired {
                        "No paired devices."
                    } else if list.busy {
                        "Scanning…"
                    } else {
                        "No nearby devices. Put a device in pairing mode."
                    },
                );
            }
        }
    });
    footer.separator();
    if footer.small_button("More Bluetooth settings").clicked() {
        out.push(Command::Uri(uri::BLUETOOTH));
    }
    msg(&mut footer, p, "Pairing may show a Windows confirmation.");
}

fn bluetooth_remove_card(
    ui: &mut Ui,
    p: Palette,
    list: &BluetoothList,
    id: String,
    input: &mut PanelInput,
    out: &mut Vec<Command>,
) {
    if input.scroll_to_bluetooth_choice {
        ui.scroll_to_cursor(Some(Align::TOP));
        input.scroll_to_bluetooth_choice = false;
    }
    let name = list
        .devices
        .iter()
        .find(|d| d.id == id)
        .map_or("this device", |d| d.name.as_str());
    msg(
        ui,
        p,
        &format!("Remove {name} from Windows paired devices?"),
    );
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(!list.busy, Button::new("Remove device"))
            .clicked()
        {
            out.push(Command::BluetoothUnpair(id));
            input.confirm_remove = None;
        }
        if ui.button("Cancel").clicked() {
            input.confirm_remove = None;
        }
    });
    ui.separator();
}

fn bluetooth_row(
    ui: &mut Ui,
    p: Palette,
    d: &BluetoothEntry,
    busy: bool,
    input: &mut PanelInput,
    out: &mut Vec<Command>,
) {
    ui.push_id(&d.id, |ui| {
        let Some(RowRects {
            row: r,
            label,
            action,
        }) = row_rects(ui, 48.0, 84.0)
        else {
            return;
        };
        let mut row = sub_ui(ui, r);
        if d.connected {
            row.painter().rect_filled(r, 6.0, p.tile);
        }
        glyph(
            row.painter(),
            pos2(r.left() + 17.0, r.center().y),
            Icon::Bluetooth,
            if d.connected { p.accent } else { p.text },
        );
        let detail = match (d.connected, d.paired) {
            (true, _) => "Connected",
            (false, true) => "Paired",
            (false, false) => "Available",
        };
        fitted(row.painter(), line_rect(label, -8.0), &d.name, 14.0, p.text);
        fitted(row.painter(), line_rect(label, 9.0), detail, 11.0, p.muted);
        row.interact(label, Id::new(("device-name", &d.id)), Sense::hover())
            .on_hover_text(&d.name);
        if d.paired {
            if row.put(action, Button::new("Remove")).clicked() && !busy {
                input.confirm_remove = Some(d.id.clone());
                input.scroll_to_bluetooth_choice = true;
            }
        } else if d.can_pair && row.put(action, Button::new("Pair")).clicked() && !busy {
            out.push(Command::BluetoothPair(d.id.clone()));
        }
    });
}

// ---------------------------------------------------------------------------
// Launcher
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EntryKind {
    App { pinned: bool },
    File,
    Folder,
}

struct Entry<'a> {
    name: &'a str,
    detail: &'a str,
    target: &'a Path,
    args: &'a str,
    kind: EntryKind,
}

fn paint_file_icon(painter: &Painter, icon_rect: Rect, p: Palette, folder: bool) {
    if folder {
        painter.rect_filled(
            Rect::from_min_size(icon_rect.min + vec2(2.0, 5.0), vec2(20.0, 16.0)),
            3.0,
            p.accent.gamma_multiply(0.75),
        );
        painter.rect_filled(
            Rect::from_min_size(icon_rect.min + vec2(3.0, 2.0), vec2(9.0, 7.0)),
            2.0,
            p.accent,
        );
    } else {
        let sheet = icon_rect.shrink(3.0);
        painter.rect_stroke(sheet, 3.0, Stroke::new(1.2_f32, p.muted));
        for y in [7.0, 11.0, 15.0] {
            painter.line_segment(
                [
                    sheet.min + vec2(3.0, y),
                    pos2(sheet.right() - 3.0, sheet.top() + y),
                ],
                Stroke::new(1.0_f32, p.muted),
            );
        }
    }
}

fn launcher_row(
    ui: &mut Ui,
    p: Palette,
    e: &Entry<'_>,
    icons: &HashMap<String, TextureHandle>,
    shape: IconShape,
    out: &mut Vec<Command>,
) {
    let is_app = matches!(e.kind, EntryKind::App { .. });
    ui.push_id((key_of(e.target), is_app), |ui| {
        let Some(RowRects {
            row: r,
            label,
            action,
        }) = row_rects(ui, 42.0, 76.0)
        else {
            return;
        };
        let mut row = sub_ui(ui, r);
        let open_area = Rect::from_min_max(r.min, pos2(action.left() - 2.0, r.bottom()));
        let response = row.interact(open_area, row.make_persistent_id("open"), Sense::click());
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, e.name));
        row.painter()
            .rect_filled(r, 8.0, if response.hovered() { p.border } else { p.tile });
        row.painter()
            .rect_stroke(r, 8.0, Stroke::new(0.75_f32, p.border));
        if response.has_focus() {
            focus_ring(row.painter(), r, 8.0, p);
        }
        let icon_rect =
            Rect::from_center_size(pos2(r.left() + 17.0, r.center().y), vec2(24.0, 24.0));
        match e.kind {
            EntryKind::App { .. } => {
                app_icon(&row, p, icon_rect, e.name, e.target, icons, shape, out)
            }
            EntryKind::Folder => paint_file_icon(row.painter(), icon_rect, p, true),
            EntryKind::File => paint_file_icon(row.painter(), icon_rect, p, false),
        }
        fitted(row.painter(), line_rect(label, -7.0), e.name, 13.5, p.text);
        fitted(
            row.painter(),
            line_rect(label, 9.0),
            e.detail,
            10.5,
            p.muted,
        );
        if response.clicked() {
            out.push(Command::Launch {
                target: e.target.to_owned(),
                args: e.args.to_owned(),
            });
        }
        response
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(format!("{}\n{}", e.name, e.target.display()));

        match e.kind {
            EntryKind::App { pinned } => {
                let (label, tip) = if pinned {
                    ("Unpin", "Remove from dock")
                } else {
                    ("Pin", "Pin to dock")
                };
                if row
                    .put(action, Button::new(label))
                    .on_hover_text(tip)
                    .clicked()
                {
                    out.push(if pinned {
                        Command::UnpinApp(e.target.to_owned())
                    } else {
                        Command::PinApp {
                            name: e.name.to_owned(),
                            target: e.target.to_owned(),
                            args: e.args.to_owned(),
                        }
                    });
                }
            }
            EntryKind::File | EntryKind::Folder => {
                if row
                    .put(action, Button::new("Location"))
                    .on_hover_text("Show in File Explorer")
                    .clicked()
                {
                    out.push(Command::ShowInFolder(e.target.to_owned()));
                }
            }
        }
    });
}

/// Paint a user-selected icon silhouette and return the inner artwork
/// area. This never crops the original Windows logo or changes its hitbox.
pub(crate) fn icon_tile(
    painter: &Painter,
    rect: Rect,
    shape: IconShape,
    light: bool,
    alpha: f32,
) -> Rect {
    if shape == IconShape::Native {
        return rect;
    }
    let size = rect.width().min(rect.height());
    let palette = Palette::new(light);
    let radius = shape.radius(size);
    painter.rect_filled(rect, radius, palette.tile.gamma_multiply(alpha));
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(1.0_f32, palette.border.gamma_multiply(alpha)),
    );
    rect.shrink(shape.artwork_inset(size))
}

fn paint_embedded_icon(p: &Painter, rect: Rect, key: &str, bytes: &[u8]) -> bool {
    paint_embedded(p, rect, key, bytes, false, 1.0)
}

/// `fitted` artwork fills its slot exactly like an application icon.
fn paint_embedded(
    p: &Painter,
    rect: Rect,
    key: &str,
    bytes: &[u8],
    fitted: bool,
    alpha: f32,
) -> bool {
    // Cache the supplied artwork in egui, including for launcher and update pages.
    let edge = if fitted {
        crate::platform::icons::texture_edge()
    } else {
        0
    };
    let id = Id::new(("embedded-icon", key, edge));
    let ctx = p.ctx();
    let cached = ctx.data_mut(|d| d.get_temp::<Option<TextureHandle>>(id));
    let texture = cached.unwrap_or_else(|| {
        let loaded = ::image::load_from_memory_with_format(bytes, ::image::ImageFormat::Ico)
            .ok()
            .map(|image| {
                let mut rgba = image.into_rgba8();
                let pixels = if fitted {
                    crate::icon_art::premultiply(&mut rgba);
                    fitted_icon(&crate::icon_art::trim(rgba))
                } else {
                    ColorImage::from_rgba_unmultiplied(
                        [rgba.width() as usize, rgba.height() as usize],
                        rgba.as_raw(),
                    )
                };
                ctx.load_texture(key, pixels, ICON_TEXTURE)
            });
        ctx.data_mut(|d| d.insert_temp(id, loaded.clone()));
        loaded
    });
    if let Some(texture) = texture {
        p.image(
            texture.id(),
            rect,
            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
            Color32::WHITE.gamma_multiply(alpha),
        );
        return true;
    }
    false
}

fn recycle_bin_artwork(full: bool) -> (&'static str, &'static [u8]) {
    if full {
        (
            "recycle-bin-full",
            include_bytes!(concat!(env!("OUT_DIR"), "/RecycleBin-Full.ico")),
        )
    } else {
        (
            "recycle-bin-empty",
            include_bytes!(concat!(env!("OUT_DIR"), "/RecycleBin-Empty.ico")),
        )
    }
}

/// The dock's Recycle Bin. Its ribs turn blue while the bin holds files.
/// Returns false when the artwork is missing.
pub(crate) fn recycle_bin_icon(p: &Painter, rect: Rect, full: bool, alpha: f32) -> bool {
    let (key, bytes) = recycle_bin_artwork(full);
    paint_embedded(p, rect, key, bytes, true, alpha)
}

#[cfg(test)]
#[test]
fn dock_artwork_decodes_at_full_size() {
    for (name, bytes) in required_artwork() {
        if name == "Start" || name.starts_with("Settings ") || name.starts_with("Recycle Bin") {
            let art = ::image::load_from_memory_with_format(bytes, ::image::ImageFormat::Ico)
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!((art.width(), art.height()), (256, 256), "{name}");
            assert_eq!(
                art.to_rgba8().get_pixel(0, 0)[3],
                0,
                "{name} needs a transparent background"
            );
        }
    }
    assert_ne!(recycle_bin_artwork(true), recycle_bin_artwork(false));
}

fn settings_app_artwork(light: bool) -> (&'static str, &'static [u8]) {
    if light {
        (
            "settings-artwork-light",
            include_bytes!(concat!(env!("OUT_DIR"), "/DesktopUI-SettingsIcon-Dark.ico")),
        )
    } else {
        (
            "settings-artwork-dark",
            include_bytes!(concat!(env!("OUT_DIR"), "/DesktopUI-White.ico")),
        )
    }
}

#[cfg(test)]
#[test]
fn settings_artwork_follows_theme() {
    let (light_key, light_bytes) = settings_app_artwork(true);
    let (dark_key, dark_bytes) = settings_app_artwork(false);
    assert_ne!(
        light_key, dark_key,
        "each theme needs its own texture cache"
    );
    assert_eq!(
        light_bytes,
        include_bytes!(concat!(env!("OUT_DIR"), "/DesktopUI-SettingsIcon-Dark.ico")).as_slice()
    );
    assert_eq!(
        dark_bytes,
        include_bytes!(concat!(env!("OUT_DIR"), "/DesktopUI-White.ico")).as_slice()
    );
}

/// The DesktopUI logo, with the settings artwork as fallback.
fn app_logo(p: &Painter, rect: Rect, light: bool, shape: IconShape) {
    let bytes = include_bytes!(concat!(env!("OUT_DIR"), "/DesktopUI.ico"));
    if !paint_embedded(p, rect, "desktopui-logo", bytes, true, 1.0) {
        settings_app_icon(p, rect, light, shape);
    }
}

/// The mark on a round window button: a cross, a line, or two corners that
/// point outwards (enlarge) or inwards (restore).
fn window_button_glyph(p: &Painter, center: Pos2, radius: f32, id: &str, maximized: bool) {
    let ink = Color32::from_black_alpha(165);
    let line = Stroke::new(radius * 0.2, ink);
    let arm = radius * 0.38;
    match id {
        "close" => {
            p.line_segment([center - vec2(arm, arm), center + vec2(arm, arm)], line);
            p.line_segment([center - vec2(arm, -arm), center + vec2(arm, -arm)], line);
        }
        "minimize" => {
            let arm = radius * 0.5;
            p.line_segment([center - vec2(arm, 0.0), center + vec2(arm, 0.0)], line);
        }
        _ => {
            for side in [-1.0_f32, 1.0] {
                let at = |x: f32, y: f32| center + vec2(x, y) * radius * side;
                let corner = if maximized {
                    vec![at(0.08, 0.08), at(0.58, 0.08), at(0.08, 0.58)]
                } else {
                    vec![at(0.46, 0.46), at(-0.14, 0.46), at(0.46, -0.14)]
                };
                p.add(Shape::convex_polygon(corner, ink, Stroke::NONE));
            }
        }
    }
}

/// Theme-specific DesktopUI settings artwork, with an original drawn gear as fallback.
pub fn settings_app_icon(p: &Painter, rect: Rect, light: bool, shape: IconShape) {
    let (key, bytes) = settings_app_artwork(light);
    if paint_embedded(p, rect, key, bytes, true, 1.0) {
        return;
    }
    let size = rect.width().min(rect.height());
    if size <= 0.0 {
        return;
    }
    let c = rect.center();
    let radius = shape.radius(size);
    let (base, edge, steel, highlight, hub) = if light {
        (
            Color32::from_rgb(217, 223, 230),
            Color32::from_rgb(164, 174, 186),
            Color32::from_rgb(77, 91, 108),
            Color32::from_rgb(248, 250, 253),
            Color32::from_rgb(38, 109, 159),
        )
    } else {
        (
            Color32::from_rgb(52, 62, 77),
            Color32::from_rgb(96, 111, 131),
            Color32::from_rgb(195, 208, 224),
            Color32::from_rgb(235, 242, 250),
            Color32::from_rgb(102, 188, 233),
        )
    };
    p.rect_filled(rect, radius, base);
    p.rect_stroke(rect, radius, Stroke::new((size * 0.025).max(0.7), edge));
    let core = size * 0.238;
    let root = size * 0.20;
    let tip = size * 0.326;
    p.circle_filled(c, core, steel);
    // Ten individually drawn trapezoidal teeth form a distinct gear.
    for i in 0..10 {
        let a = i as f32 * TAU / 10.0;
        let at = |angle: f32, r: f32| c + vec2(angle.cos(), angle.sin()) * r;
        p.add(Shape::convex_polygon(
            vec![
                at(a - 0.23, root),
                at(a - 0.12, tip),
                at(a + 0.12, tip),
                at(a + 0.23, root),
            ],
            steel,
            Stroke::NONE,
        ));
    }
    p.circle_filled(c, size * 0.152, base);
    p.circle_stroke(
        c,
        size * 0.163,
        Stroke::new((size * 0.025).max(0.65), highlight),
    );
    p.circle_filled(c, size * 0.083, hub);
}

fn built_in_settings_row(
    ui: &mut Ui,
    p: Palette,
    light: bool,
    shape: IconShape,
    out: &mut Vec<Command>,
) {
    let Some(RowRects {
        row: r,
        label,
        action,
    }) = row_rects(ui, 42.0, 76.0)
    else {
        return;
    };
    let row = sub_ui(ui, r);
    let response = row.interact(
        r,
        row.make_persistent_id("internal-settings-row"),
        Sense::click(),
    );
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, "DesktopUI Settings"));
    if response.hovered() {
        row.painter().rect_filled(r, 6.0, p.tile);
    }
    if response.has_focus() {
        focus_ring(row.painter(), r, 6.0, p);
    }
    settings_app_icon(
        row.painter(),
        Rect::from_center_size(pos2(r.left() + 17.0, r.center().y), vec2(25.0, 25.0)),
        light,
        shape,
    );
    fitted(
        row.painter(),
        line_rect(label, -7.0),
        "DesktopUI Settings",
        13.5,
        p.text,
    );
    fitted(
        row.painter(),
        line_rect(label, 9.0),
        "Built-in app",
        10.5,
        p.muted,
    );
    fitted(row.painter(), action, "Pinned", 11.0, p.muted);
    if response.clicked() {
        out.push(Command::Settings);
    }
}

fn app_icon(
    ui: &Ui,
    p: Palette,
    r: Rect,
    _name: &str,
    target: &Path,
    icons: &HashMap<String, TextureHandle>,
    shape: IconShape,
    out: &mut Vec<Command>,
) {
    let r = icon_tile(ui.painter(), r, shape, p.text.r() < 128, 1.0);
    if let Some(icon) = icons.get(&key_of(target)) {
        ui.painter().image(
            icon.id(),
            r,
            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        // A neutral application-window placeholder, never a numbered or
        // lettered tile. The actual Shell icon replaces it when available.
        let painter = ui.painter();
        painter.rect_filled(r, 5.0, p.tile);
        let window = r.shrink(4.0);
        painter.rect_stroke(window, 2.0, Stroke::new(1.4_f32, p.muted));
        painter.line_segment(
            [
                window.left_top() + vec2(0.0, 5.0),
                window.right_top() + vec2(0.0, 5.0),
            ],
            Stroke::new(1.2_f32, p.muted),
        );
        out.push(Command::RequestIcon(target.to_owned()));
    }
}

/// Applications matching `query`, best match first, ties broken by name.
fn rank_apps<'a>(apps: &'a [LauncherEntry], query: &str) -> Vec<&'a LauncherEntry> {
    let mut matching: Vec<_> = apps
        .iter()
        .filter_map(|e| {
            crate::search_ranking::app_rank(&e.name, query)
                .or_else(|| {
                    let exe = e.target.file_stem()?.to_str()?;
                    if e.target.extension()?.eq_ignore_ascii_case("exe") {
                        crate::search_ranking::app_rank(exe, query)
                    } else {
                        None
                    }
                })
                .map(|rank| (rank, e))
        })
        .collect();
    matching.sort_by_cached_key(|(rank, e)| (*rank, e.name.to_lowercase()));
    matching.into_iter().map(|(_, e)| e).collect()
}

#[derive(Clone)]
pub(crate) struct LauncherRankCache {
    revision: u64,
    source: usize,
    len: usize,
    query: String,
    kind: SearchKind,
    rules: Vec<crate::settings::AppRule>,
    recent: Vec<crate::settings::PinnedApp>,
    frequent: HashMap<String, u32>,
    recent_first: bool,
    frequent_first: bool,
    grouped: bool,
    matches: Vec<LauncherEntry>,
}
impl LauncherRankCache {
    fn valid(
        &self,
        apps: &[LauncherEntry],
        query: &str,
        settings: &Settings,
        input: &PanelInput,
    ) -> bool {
        self.revision == input.catalogue_revision
            && self.source == apps.as_ptr() as usize
            && self.len == apps.len()
            && self.query == query
            && self.kind == input.search_kind
            && self.rules == settings.app_rules
            && self.recent == settings.recent_apps
            && self.frequent == input.frequent
            && self.recent_first == settings.launcher_recent_first
            && self.frequent_first == settings.show_frequent_apps
            && self.grouped == settings.launcher_group_sources
    }
}

// A fixed-height virtual list inside the existing outer scroll area. Spacer
// rows preserve scroll extent without constructing thousands of widgets.
fn virtual_launcher_rows(
    ui: &mut Ui,
    count: usize,
    row_h: f32,
    mut render: impl FnMut(&mut Ui, usize),
) {
    let spacing = ui.spacing().item_spacing.y;
    let step = (row_h + spacing).max(1.0);
    let top = ui.cursor().top();
    let clip = ui.clip_rect();
    let first = (((clip.top() - top) / step).floor() as isize - 1).max(0) as usize;
    let first = first.min(count);
    let end = (((clip.bottom() - top) / step).ceil() as isize + 2).max(0) as usize;
    let end = end.max(first).min(count);
    let skip = |ui: &mut Ui, n: usize| {
        if n > 0 {
            ui.allocate_space(vec2(
                ui.available_width().max(1.0),
                (n as f32 * step - spacing).max(0.0),
            ));
        }
    };
    skip(ui, first);
    for index in first..end {
        render(ui, index);
    }
    skip(ui, count - end);
}

/// What pressing Enter in the search box should do.
fn enter_command(
    show_apps: bool,
    show_files: bool,
    query: &str,
    settings_match: bool,
    matching: &[&LauncherEntry],
    files: &FileSearchResult,
    valid_files: bool,
) -> Option<Command> {
    let first_file = || {
        if !(show_files && valid_files && !files.busy) {
            return None;
        }
        files.files.first().map(|f| Command::Launch {
            target: f.path.clone(),
            args: String::new(),
        })
    };
    if !show_apps {
        return first_file();
    }
    let wants_settings = settings_match
        && (matching.is_empty()
            || query.eq_ignore_ascii_case("settings")
            || query.eq_ignore_ascii_case("desktopui settings"));
    if wants_settings {
        Some(Command::Settings)
    } else if let Some(e) = matching.first() {
        Some(Command::Launch {
            target: e.target.clone(),
            args: e.args.clone(),
        })
    } else {
        first_file()
    }
}

/// Everything the launcher's result list needs, computed once per frame.
struct LauncherView<'a> {
    query: &'a str,
    kind: SearchKind,
    matching: &'a [&'a LauncherEntry],
    settings_match: bool,
    valid_files: bool,
}

fn launcher_heading(ui: &mut Ui, p: Palette, title: &str) {
    ui.label(RichText::new(title).size(15.0).strong().color(p.text));
}

fn launcher_centered_label(painter: &Painter, rect: Rect, name: &str, p: Palette) {
    if !rect.is_positive() {
        return;
    }
    let text: String = name.chars().take(MAX_LABEL_CHARS).collect();
    let galley = painter.layout_no_wrap(text, FontId::proportional(12.0), p.text);
    if galley.size().x <= rect.width() {
        painter.galley(rect.center() - galley.size() / 2.0, galley, p.text);
    } else {
        fitted(painter, rect, name, 12.0, p.text);
    }
}

fn launcher_pinned(
    ui: &mut Ui,
    p: Palette,
    light: bool,
    settings: &Settings,
    icons: &HashMap<String, TextureHandle>,
    out: &mut Vec<Command>,
) {
    launcher_heading(ui, p, "Pinned");
    let columns = ((ui.available_width() + 8.0) / 78.0)
        .floor()
        .clamp(1.0, 5.0) as usize;
    let width = ((ui.available_width() - (columns - 1) as f32 * 8.0) / columns as f32).max(1.0);
    let count = settings.pinned.len() + 1;
    virtual_launcher_rows(ui, count.div_ceil(columns), 70.0, |ui, row_index| {
        let base = row_index * columns;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            for index in base..(base + columns).min(count) {
                let (rect, response) = ui.allocate_exact_size(vec2(width, 70.0), Sense::click());
                if !ui.is_rect_visible(rect) {
                    continue;
                }
                let painter = ui.painter();
                if response.hovered() {
                    painter.rect_filled(rect, 9.0, p.tile);
                }
                if response.has_focus() {
                    focus_ring(painter, rect, 9.0, p);
                }
                let size = 40.0_f32.min((width - 8.0).max(1.0));
                let image = Rect::from_center_size(
                    pos2(rect.center().x, rect.top() + 24.0),
                    vec2(size, size),
                );
                let label_rect = Rect::from_min_max(
                    pos2(rect.left() + 3.0, rect.top() + 48.0),
                    pos2(rect.right() - 3.0, rect.bottom() - 4.0),
                );
                // Keep the user's pin order; built-in Settings is always available.
                if let Some(pin) = settings.pinned.get(index) {
                    app_icon(
                        ui,
                        p,
                        image,
                        &pin.name,
                        &pin.path,
                        icons,
                        settings.icon_shape,
                        out,
                    );
                    launcher_centered_label(painter, label_rect, &pin.name, p);
                    response.widget_info(|| {
                        WidgetInfo::labeled(WidgetType::Button, true, pin.name.as_str())
                    });
                    if response.clicked() {
                        out.push(Command::Launch {
                            target: pin.path.clone(),
                            args: pin.args.clone(),
                        });
                    }
                    response.context_menu(|ui| {
                        if ui.button("Unpin").clicked() {
                            out.push(Command::UnpinApp(pin.path.clone()));
                            ui.close_menu();
                        }
                    });
                    response
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(pin.name.as_str());
                } else {
                    settings_app_icon(painter, image, light, settings.icon_shape);
                    launcher_centered_label(painter, label_rect, "Settings", p);
                    response.widget_info(|| {
                        WidgetInfo::labeled(WidgetType::Button, true, "DesktopUI Settings")
                    });
                    if response.clicked() {
                        out.push(Command::Settings);
                    }
                    response
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text("DesktopUI Settings");
                }
            }
        });
    });
    ui.add_space(5.0);
}

fn recent_kind(entry: &crate::platform::dock_extras::Entry) -> (&'static str, bool) {
    if entry.folder {
        return ("Folder", false);
    }
    // Recent items can be Windows shortcuts. Their display names may omit
    // the real extension, so do not guess a folder or read its target here.
    let extension = Path::new(&entry.name)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    if extension.eq_ignore_ascii_case("zip") {
        ("ZIP archive", true)
    } else if extension.eq_ignore_ascii_case("pdf") {
        ("PDF document", false)
    } else {
        ("Recent item", false)
    }
}

fn launcher_recent(
    ui: &mut Ui,
    p: Palette,
    recent: &[crate::platform::dock_extras::Entry],
    limit: usize,
    out: &mut Vec<Command>,
) {
    launcher_heading(ui, p, "Recent documents");
    for entry in recent.iter().take(limit) {
        ui.push_id(("recent", &entry.path), |ui| {
            let (r, response) =
                ui.allocate_exact_size(vec2(ui.available_width().max(1.0), 42.0), Sense::click());
            if !ui.is_rect_visible(r) {
                return;
            }
            response
                .widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, entry.name.as_str()));
            let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(r));
            painter.rect_filled(r, 8.0, if response.hovered() { p.border } else { p.tile });
            painter.rect_stroke(r, 8.0, Stroke::new(0.75_f32, p.border));
            if response.has_focus() {
                focus_ring(&painter, r, 8.0, p);
            }
            let (kind, archive) = recent_kind(entry);
            let image =
                Rect::from_center_size(pos2(r.left() + 24.0, r.center().y), vec2(23.0, 23.0));
            if archive {
                let paper = image.shrink2(vec2(3.0, 1.0));
                painter.rect_filled(paper, 2.5, Color32::from_rgb(232, 172, 64));
                let ink = Color32::from_rgb(101, 70, 25);
                for y in 0..4 {
                    let point = pos2(
                        paper.center().x + if y % 2 == 0 { -1.0 } else { 0.0 },
                        paper.top() + 3.0 + y as f32 * 2.5,
                    );
                    painter.rect_filled(Rect::from_min_size(point, vec2(2.0, 1.5)), 0.0, ink);
                }
                painter.rect_filled(
                    Rect::from_center_size(
                        pos2(paper.center().x, paper.bottom() - 4.0),
                        vec2(3.0, 4.0),
                    ),
                    1.0,
                    ink,
                );
            } else {
                paint_file_icon(&painter, image, p, entry.folder);
            }
            let text = Rect::from_min_max(
                pos2(r.left() + 47.0, r.top()),
                pos2((r.right() - 10.0).max(r.left() + 47.0), r.bottom()),
            );
            fitted(&painter, line_rect(text, -7.0), &entry.name, 13.0, p.text);
            fitted(&painter, line_rect(text, 9.0), kind, 11.0, p.muted);
            if response.clicked() {
                out.push(Command::Launch {
                    target: entry.path.clone(),
                    args: String::new(),
                });
            }
            response
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(entry.name.as_str());
        });
    }
    ui.add_space(5.0);
}

fn app_source_class(path: &Path) -> u8 {
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        0
    } else if path
        .to_string_lossy()
        .to_ascii_lowercase()
        .starts_with("shell:appsfolder")
    {
        1
    } else {
        2
    }
}
#[allow(clippy::too_many_arguments)]
fn launcher_apps_section(
    ui: &mut Ui,
    p: Palette,
    light: bool,
    v: &LauncherView<'_>,
    loading: bool,
    apps_empty: bool,
    settings: &Settings,
    icons: &HashMap<String, TextureHandle>,
    out: &mut Vec<Command>,
) {
    let query_empty = v.query.is_empty();
    launcher_heading(
        ui,
        p,
        if query_empty {
            "All apps"
        } else {
            "Applications"
        },
    );
    if loading && apps_empty {
        scan_status(ui, p, true, None, "Loading installed apps…");
    }
    if !query_empty && v.settings_match {
        built_in_settings_row(ui, p, light, settings.icon_shape, out);
    }
    if v.matching.is_empty() && !loading && !v.settings_match {
        msg(ui, p, "No matching applications.");
    }
    let pinned_keys: std::collections::HashSet<_> = settings
        .pinned
        .iter()
        .map(|pin| key_of(&pin.path))
        .collect();
    let eligible: Vec<_> = v
        .matching
        .iter()
        .copied()
        .filter(|e| !query_empty || !pinned_keys.contains(&key_of(&e.target)))
        .collect();
    let mut draw_group = |ui: &mut Ui, group: &[&LauncherEntry]| {
        virtual_launcher_rows(ui, group.len(), 42.0, |ui, index| {
            let e = group[index];
            let pinned = pinned_keys.contains(&key_of(&e.target));
            launcher_row(
                ui,
                p,
                &Entry {
                    name: &e.name,
                    detail: if pinned { "Pinned" } else { "Application" },
                    target: &e.target,
                    args: &e.args,
                    kind: EntryKind::App { pinned },
                },
                icons,
                settings.icon_shape,
                out,
            );
        });
    };
    if query_empty && settings.launcher_group_sources {
        for class in 0..3 {
            let group: Vec<_> = eligible
                .iter()
                .copied()
                .filter(|entry| app_source_class(&entry.target) == class)
                .collect();
            if group.is_empty() {
                continue;
            }
            launcher_heading(
                ui,
                p,
                match class {
                    0 => "Desktop apps",
                    1 => "Packaged apps",
                    _ => "Other shortcuts",
                },
            );
            draw_group(ui, &group);
        }
    } else {
        draw_group(ui, &eligible);
    }
}

fn launcher_files_section(
    ui: &mut Ui,
    p: Palette,
    v: &LauncherView<'_>,
    files: &FileSearchResult,
    icons: &HashMap<String, TextureHandle>,
    out: &mut Vec<Command>,
) {
    launcher_heading(ui, p, "Files and folders");
    if v.query.is_empty() {
        msg(
            ui,
            p,
            "Enter a filename or folder name to search your personal folders.",
        );
    } else if v.query.chars().count() < 2 {
        msg(ui, p, "Enter at least two characters to search files.");
    } else if !v.valid_files || (files.busy && files.files.is_empty()) {
        scan_status(ui, p, true, None, "Searching personal folders…");
    } else if files.files.is_empty() {
        msg(ui, p, "No matching files in personal folders.");
    } else {
        if files.busy {
            scan_status(ui, p, true, None, "More matches may appear…");
        }
        virtual_launcher_rows(ui, files.files.len(), 42.0, |ui, index| {
            let file = &files.files[index];
            let parent = file
                .path
                .parent()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
            let kind_label = if file.folder { "Folder" } else { "File" };
            launcher_row(
                ui,
                p,
                &Entry {
                    name: &file.name,
                    detail: &format!("{kind_label} · {parent}"),
                    target: &file.path,
                    args: "",
                    kind: if file.folder {
                        EntryKind::Folder
                    } else {
                        EntryKind::File
                    },
                },
                icons,
                IconShape::Native,
                out,
            );
        });
    }
    if v.valid_files && files.limited {
        msg(
            ui,
            p,
            "Search limited to indexed personal folders. Enter an exact local path for other files.",
        );
    }
}

#[allow(clippy::too_many_arguments)]
#[allow(dead_code)]
fn legacy_launcher(
    ui: &mut Ui,
    rect: Rect,
    light: bool,
    apps: &[LauncherEntry],
    files: &FileSearchResult,
    recent: &[crate::platform::dock_extras::Entry],
    settings: &Settings,
    icons: &HashMap<String, TextureHandle>,
    input: &mut PanelInput,
    loading: bool,
    notice: Option<&str>,
    out: &mut Vec<Command>,
) {
    let p = Palette::for_settings(light, true);
    p.paint_shell(ui.painter(), rect);
    let bounds = rect.shrink(PANEL_PAD);
    let mut content = sub_ui(ui, bounds);
    p.apply_settings(&mut content, light);
    content.spacing_mut().item_spacing = vec2(8.0, 7.0);
    // The popover is modal within the launcher; covered rows must never
    // receive a click, key activation or scroll while power options are open.
    let menu_was_open = input.power_menu_open;
    if menu_was_open {
        content.disable();
        content.set_opacity(1.0);
    }

    if launcher_header(
        &mut content,
        p,
        loading,
        settings_motion_enabled(settings) && !settings.low_resource_mode,
    )
    .clicked()
    {
        out.push(Command::LauncherRefresh);
        if settings.personal_file_search && input.search_kind.indexes_files(&input.search) {
            out.push(Command::SearchFiles {
                query: input.search.clone(),
                refresh: true,
            });
        }
    }
    let response = launcher_search_box(&mut content, p, settings, &mut input.search);
    if input.autofocus && !menu_was_open {
        response.request_focus();
        input.autofocus = false;
    }
    let query = input.search.trim().to_owned();
    let before = input.search_kind;
    launcher_filters(&mut content, p, &mut input.search_kind);
    if !settings.personal_file_search && input.search_kind == SearchKind::Files {
        input.search_kind = SearchKind::Apps;
        msg(
            &mut content,
            p,
            "Personal file search is disabled in Privacy & Safety.",
        );
    }
    // Filename indexing is explicit: do not scan personal folders for app
    // lookups, single letters, or while typing into the ordinary launcher.
    if response.changed() || before != input.search_kind {
        if settings.personal_file_search && input.search_kind.indexes_files(&query) {
            out.push(Command::SearchFiles {
                query: query.clone(),
                refresh: false,
            });
        } else if before == SearchKind::Files {
            out.push(Command::SearchFiles {
                query: String::new(),
                refresh: false,
            });
        }
    }

    if !input
        .rank_cache
        .as_ref()
        .is_some_and(|cache| cache.valid(apps, &query, settings, input))
    {
        let mut matching = if input.search_kind == SearchKind::Files {
            Vec::new()
        } else {
            rank_apps(apps, &query)
        };
        if input.search_kind != SearchKind::Files && !query.is_empty() {
            // Aliases are explicit user-provided labels, never commands or paths.
            let aliases: HashMap<_, _> = settings
                .app_rules
                .iter()
                .filter(|r| !r.launch_alias.is_empty())
                .map(|r| (key_of(&r.app), r.launch_alias.as_str()))
                .collect();
            if !aliases.is_empty() {
                for app in apps {
                    if aliases.get(&key_of(&app.target)).is_some_and(|alias| {
                        crate::search_ranking::app_rank(alias, &query).is_some()
                    }) && !matching.contains(&app)
                    {
                        matching.push(app);
                    }
                }
            }
        }
        let excluded: std::collections::HashSet<_> = settings
            .app_rules
            .iter()
            .filter(|r| r.hide_from_launcher)
            .map(|r| key_of(&r.app))
            .collect();
        if !excluded.is_empty() {
            matching.retain(|entry| !excluded.contains(&key_of(&entry.target)));
        }
        if settings.launcher_recent_first && query.is_empty() {
            let recent: HashMap<_, _> = settings
                .recent_apps
                .iter()
                .enumerate()
                .map(|(i, p)| (key_of(&p.path), i))
                .collect();
            matching.sort_by_key(|app| {
                recent
                    .get(&key_of(&app.target))
                    .copied()
                    .unwrap_or(usize::MAX)
            });
        } else if settings.show_frequent_apps && query.is_empty() {
            matching.sort_by_key(|app| {
                std::cmp::Reverse(
                    input
                        .frequent
                        .get(&key_of(&app.target))
                        .copied()
                        .unwrap_or(0),
                )
            });
        }

        if settings.launcher_group_sources && query.is_empty() {
            matching.sort_by_cached_key(|app| app_source_class(&app.target));
        }
        input.rank_cache = Some(LauncherRankCache {
            revision: input.catalogue_revision,
            source: apps.as_ptr() as usize,
            len: apps.len(),
            query: query.clone(),
            kind: input.search_kind,
            rules: settings.app_rules.clone(),
            recent: settings.recent_apps.clone(),
            frequent: input.frequent.clone(),
            recent_first: settings.launcher_recent_first,
            frequent_first: settings.show_frequent_apps,
            grouped: settings.launcher_group_sources,
            matches: matching.into_iter().cloned().collect(),
        });
    }
    let matching: Vec<_> = input
        .rank_cache
        .as_ref()
        .map(|cache| cache.matches.iter().collect())
        .unwrap_or_default();
    let view = LauncherView {
        query: &query,
        kind: input.search_kind,
        matching: &matching,
        settings_match: crate::search_ranking::app_rank("DesktopUI Settings", &query).is_some(),
        valid_files: files.query.trim() == query,
    };
    let show_apps = view.kind != SearchKind::Files;
    let show_files = view.kind == SearchKind::Files;

    let mut footer = scroll_body(&mut content, bounds, 46.0, "launcher-scroll-v4", |ui| {
        if let Some(n) = notice {
            msg(ui, p, n);
        }
        if settings.quick_calculator {
            if let Some(result) = crate::dock_features::quick_result(&query) {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&result).size(23.).strong());
                    if ui.button("Copy").clicked() {
                        ui.output_mut(|o| o.copied_text = result.clone());
                    }
                });
            }
        }
        if settings.quick_commands && !query.is_empty() {
            let lower = query.to_lowercase();
            for (label, cmd) in [
                ("Display settings", Command::View(Page::Display)),
                ("Sound settings", Command::View(Page::Sound)),
                ("Bluetooth", Command::View(Page::Bluetooth)),
                ("Wi-Fi", Command::View(Page::Wifi)),
                ("Task View", Command::Shortcut(&[0x5b, 0x09])),
                ("Notification center", Command::View(Page::Notifications)),
                ("Recycle Bin", Command::Uri("shell:RecycleBinFolder")),
            ] {
                if label.to_lowercase().contains(&lower) && ui.button(label).clicked() {
                    out.push(cmd);
                }
            }
        }
        if !query.is_empty() && settings.launcher_settings_search && show_apps {
            let q = query.to_lowercase();
            let topbar = ["topbar", "top bar", "menu bar", "battery percentage"]
                .iter()
                .any(|name| q.contains(*name));
            if topbar && ui.button("Settings · TopBar").clicked() {
                open_settings_link(ui.ctx(), SettingsTab::Appearance, DesktopPage::Topbar);
                out.push(Command::Settings);
            }
            if q.len() >= 2
                && catalog::matches(SettingsTab::ControlCenter, &q)
                && ui.button("Settings · Control Center").clicked()
            {
                open_settings_link(ui.ctx(), SettingsTab::ControlCenter, ());
                out.push(Command::Settings);
            }
            for entry in catalog::DESKTOP {
                if q.len() >= 2
                    && (entry.label.to_lowercase().contains(&q)
                        || entry.keywords.contains(q.as_str()))
                {
                    if ui.button(format!("Settings · {}", entry.label)).clicked() {
                        open_settings_link(ui.ctx(), SettingsTab::Appearance, entry.page);
                        ui.ctx()
                            .data_mut(|d| d.insert_temp(Id::new("dock-icons-topbar"), false));
                        out.push(Command::Settings);
                    }
                }
            }
            for entry in catalog::GENERAL {
                if q.len() >= 2
                    && (entry.label.to_lowercase().contains(&q)
                        || entry.keywords.contains(q.as_str()))
                {
                    if ui.button(format!("Settings · {}", entry.label)).clicked() {
                        open_settings_link(ui.ctx(), SettingsTab::System, entry.page);
                        out.push(Command::Settings);
                    }
                }
            }
        }
        if !query.is_empty() && settings.launcher_windows_settings_search && show_apps {
            let q = query.to_lowercase();
            for (label, uri) in [
                ("Windows display settings", uri::DISPLAY),
                ("Windows sound settings", uri::SOUND),
                ("Windows taskbar settings", uri::TASKBAR),
                ("Windows accessibility settings", uri::ACCESSIBILITY),
                ("Windows settings", uri::SETTINGS),
            ] {
                if q.len() >= 2 && label.to_lowercase().contains(&q) && ui.button(label).clicked() {
                    out.push(Command::Uri(uri));
                }
            }
        }
        if query.is_empty() && show_apps {
            launcher_pinned(ui, p, light, settings, icons, out);
        }
        if settings.recent_documents && query.is_empty() && show_files && !recent.is_empty() {
            launcher_recent(ui, p, recent, settings.recent_document_limit as usize, out);
        }
        if show_apps {
            launcher_apps_section(
                ui,
                p,
                light,
                &view,
                loading,
                apps.is_empty(),
                settings,
                icons,
                out,
            );
        }
        if view.kind == SearchKind::All && !query.is_empty() {
            msg(ui, p, "Select Files to search personal folders.");
        }
        if show_files {
            launcher_files_section(ui, p, &view, files, icons, out);
        }
    });

    // A single-line TextEdit surrenders focus when Enter is pressed, so
    // `has_focus()` alone is already false on the frame that matters.
    let submitted =
        (response.has_focus() || response.lost_focus()) && ui.input(|i| i.key_pressed(Key::Enter));
    if !menu_was_open
        && submitted
        && !query.is_empty()
        && !(settings.quick_calculator && crate::dock_features::quick_result(&query).is_some())
    {
        out.extend(enter_command(
            show_apps,
            show_files,
            &query,
            view.settings_match,
            &matching,
            files,
            view.valid_files,
        ));
    }

    footer.separator();
    let before_footer = out.len();
    let power_button = launcher_footer(&mut footer, p, out);
    let menu_rect = launcher_power_rect(bounds, power_button);
    if out.len() > before_footer && matches!(out.last(), Some(Command::PowerMenu)) {
        // Normal-sized launchers use the matching in-panel popover. Retain
        // the existing native menu as a fallback on severely constrained displays.
        if menu_rect.is_some() {
            out.pop();
            input.power_menu_open = true;
            response.surrender_focus();
            ui.ctx().request_repaint();
        }
    }
    if input.power_menu_open {
        if let Some(menu_rect) = menu_rect {
            let dismissed = menu_was_open
                && ui.input(|i| {
                    i.pointer.any_pressed()
                        && i.pointer
                            .interact_pos()
                            .is_some_and(|pos| !menu_rect.contains(pos))
                });
            if dismissed || ui.input(|i| i.key_pressed(Key::Escape)) {
                input.power_menu_open = false;
                input.autofocus = true;
                ui.ctx().request_repaint();
            } else if let Some(action) = launcher_power_popup(ui, p, menu_rect, !menu_was_open) {
                input.power_menu_open = false;
                out.push(Command::PowerAction(action));
            }
        } else {
            input.power_menu_open = false;
        }
    }
}

/// Reserve the entire header row and place the refresh action at its right
/// edge, using the same distinct-hit-target layout as the launcher footer.
fn launcher_header(ui: &mut Ui, p: Palette, loading: bool, animate: bool) -> Response {
    let (row, _) =
        ui.allocate_exact_size(vec2(ui.available_width().max(1.0), 32.0), Sense::hover());
    let button_width = 34.0_f32.min(row.width());
    let button = Rect::from_min_max(pos2(row.right() - button_width, row.top()), row.max);
    let title = Rect::from_min_max(
        row.min,
        pos2((button.left() - 8.0).max(row.left()), row.bottom()),
    );
    if title.is_positive() {
        // Keep title painting separate from the button's interaction region.
        fitted(ui.painter(), title, "Launcher", 21.0, p.text);
    }
    let response = ui.interact(button, Id::new("launcher-refresh"), Sense::click());
    let label = if loading {
        "Refreshing apps…"
    } else {
        "Refresh apps and search results"
    };
    launcher_icon_button(
        ui,
        response,
        p,
        Icon::LauncherRefresh,
        label,
        loading && animate,
    )
}

fn launcher_icon_button(
    ui: &Ui,
    response: Response,
    p: Palette,
    icon: Icon,
    label: &'static str,
    spinning: bool,
) -> Response {
    let r = response.rect;
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), label));
    let painter = ui.painter();
    painter.rect_filled(r, 8.0, if response.hovered() { p.border } else { p.tile });
    let refresh_hover = icon == Icon::LauncherRefresh && response.hovered();
    let border_color = if refresh_hover { p.accent } else { p.border };
    painter.rect_stroke(r, 8.0, Stroke::new(1.0_f32, border_color));
    if response.has_focus() {
        focus_ring(painter, r, 8.0, p);
    }
    let icon_color = if refresh_hover { p.accent } else { p.text };
    if icon == Icon::LauncherRefresh && spinning && ui.is_enabled() {
        let rotation = ui.input(|i| (i.time.fract() as f32) * TAU);
        launcher_refresh_glyph(painter, r.center(), icon_color, rotation);
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(40));
    } else {
        glyph(painter, r.center(), icon, icon_color);
    }
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(label)
}

fn launcher_search_box(
    ui: &mut Ui,
    p: Palette,
    settings: &Settings,
    search: &mut String,
) -> Response {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width().max(1.0), 36.0), Sense::hover());
    let mut row = sub_ui(ui, r);
    row.painter().rect_filled(r, 8.0, p.tile);
    row.painter()
        .rect_stroke(r, 8.0, Stroke::new(1.0_f32, p.border));
    glyph(
        row.painter(),
        pos2(r.left() + 19.0, r.center().y),
        Icon::Search,
        p.text,
    );
    let mut edit_right = r.right() - 6.0;
    if settings.shortcuts.enabled {
        if let Some(binding) = settings
            .shortcuts
            .get(crate::shortcuts::ShortcutAction::Launcher)
        {
            let label = binding.label().replace(" + ", " ");
            let galley = row
                .painter()
                .layout_no_wrap(label, FontId::proportional(11.0), p.muted);
            let width = galley.size().x + 14.0;
            if r.width() >= width + 180.0 {
                let chip = Rect::from_center_size(
                    pos2(r.right() - 8.0 - width / 2.0, r.center().y),
                    vec2(width, 22.0),
                );
                row.painter().rect_filled(chip, 5.0, p.panel);
                row.painter()
                    .rect_stroke(chip, 5.0, Stroke::new(1.0_f32, p.border));
                row.painter()
                    .galley(chip.center() - galley.size() / 2.0, galley, p.muted);
                edit_right = chip.left() - 5.0;
            }
        }
    }
    let edit_rect = Rect::from_min_max(
        pos2(r.left() + 34.0, r.top() + 3.0),
        pos2(edit_right.max(r.left() + 35.0), r.bottom() - 3.0),
    );
    let response = row.put(
        edit_rect,
        TextEdit::singleline(search)
            .frame(false)
            .desired_width(edit_rect.width())
            .font(FontId::proportional(13.5))
            .id(Id::new("launcher-search"))
            .char_limit(256)
            .hint_text(RichText::new("Search apps").color(p.muted)),
    );
    if response.has_focus() {
        row.painter()
            .rect_stroke(r.shrink(0.5), 8.0, Stroke::new(1.2_f32, p.accent));
    }
    response
}

fn launcher_filters(ui: &mut Ui, p: Palette, kind: &mut SearchKind) {
    let width = ui.available_width().min(211.0).max(1.0);
    let (r, _) = ui.allocate_exact_size(vec2(width, 30.0), Sense::hover());
    let row = sub_ui(ui, r);
    row.painter().rect_filled(r, 8.0, p.tile);
    row.painter()
        .rect_stroke(r, 8.0, Stroke::new(1.0_f32, p.border));
    let w = r.width() / 3.0;
    for (i, (value, label)) in [
        (SearchKind::All, "All"),
        (SearchKind::Apps, "Apps"),
        (SearchKind::Files, "Files"),
    ]
    .into_iter()
    .enumerate()
    {
        let segment =
            Rect::from_min_size(pos2(r.left() + w * i as f32, r.top()), vec2(w, r.height()));
        let response = row.interact(segment, Id::new(("launcher-filter", i)), Sense::click());
        let selected = *kind == value;
        response.widget_info(|| {
            WidgetInfo::selected(WidgetType::RadioButton, row.is_enabled(), selected, label)
        });
        if selected {
            row.painter()
                .rect_filled(segment.shrink(2.0), 6.0, p.accent);
        } else if response.hovered() {
            row.painter()
                .rect_filled(segment.shrink(2.0), 6.0, p.border);
        }
        if response.has_focus() {
            focus_ring(row.painter(), segment.shrink(2.0), 6.0, p);
        }
        row.painter().text(
            segment.center(),
            Align2::CENTER_CENTER,
            label,
            FontId::proportional(13.0),
            if selected { p.on_accent } else { p.text },
        );
        if response.clicked() {
            *kind = value;
        }
        response.on_hover_cursor(CursorIcon::PointingHand);
    }
}

fn launcher_footer(ui: &mut Ui, p: Palette, out: &mut Vec<Command>) -> Rect {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width().max(1.0), 32.0), Sense::hover());
    let power = Rect::from_center_size(pos2(r.right() - 17.0, r.center().y), vec2(34.0, 32.0));
    let available = (power.left() - r.left() - 9.0).max(1.0);
    let settings_w = (available * 0.40).min(103.0);
    let left = Rect::from_min_size(r.min, vec2(settings_w, r.height()));
    let right = Rect::from_min_max(
        pos2(left.right() + 5.0, r.top()),
        pos2((power.left() - 5.0).max(left.right() + 5.0), r.bottom()),
    );
    for (hit, id, icon, label, cmd) in [
        (
            left,
            "launcher-settings",
            Icon::Gear,
            "Settings",
            Command::Settings,
        ),
        (
            right,
            "launcher-windows-settings",
            Icon::Grid,
            "Windows settings",
            Command::Uri(uri::SETTINGS),
        ),
    ] {
        let response = ui.interact(hit, Id::new(id), Sense::click());
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), label));
        if response.hovered() {
            ui.painter().rect_filled(hit, 6.0, p.tile);
        }
        if response.has_focus() {
            focus_ring(ui.painter(), hit, 6.0, p);
        }
        let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(hit));
        glyph(
            &painter,
            pos2(hit.left() + 12.0, hit.center().y),
            icon,
            p.text,
        );
        fitted(
            &painter,
            Rect::from_min_max(pos2(hit.left() + 26.0, hit.top()), hit.max - vec2(3.0, 0.0)),
            label,
            12.5,
            p.text,
        );
        if response.clicked() {
            out.push(cmd);
        }
        response
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(label);
    }
    let x = left.right() + 2.0;
    ui.painter().line_segment(
        [pos2(x, r.top() + 8.0), pos2(x, r.bottom() - 8.0)],
        Stroke::new(1.0_f32, p.border),
    );
    let response = ui.interact(power, Id::new("launcher-power"), Sense::click());
    if launcher_icon_button(ui, response, p, Icon::Power, "Power options", false).clicked() {
        out.push(Command::PowerMenu);
    }
    power
}

fn launcher_power_rect(bounds: Rect, button: Rect) -> Option<Rect> {
    let height = 5.0 * 30.0 + 12.0;
    let size = vec2(152.0_f32.min(bounds.width()), height);
    let r = Rect::from_min_size(
        pos2(bounds.right() - size.x, button.top() - 10.0 - height),
        size,
    );
    (r.width() >= 110.0 && bounds.contains_rect(r)).then_some(r)
}

fn launcher_power_popup(
    ui: &mut Ui,
    p: Palette,
    rect: Rect,
    autofocus: bool,
) -> Option<crate::platform::power::PowerAction> {
    use crate::platform::power::PowerAction;
    let menu = sub_ui(ui, rect);
    menu.painter().rect_filled(rect, 10.0, p.tile);
    menu.painter().rect_stroke(
        rect,
        10.0,
        Stroke::new(1.0_f32, p.muted.gamma_multiply(0.65)),
    );
    let mut selected = None;
    let focused = menu
        .ctx()
        .memory(|mem| (0..5_usize).find(|i| mem.has_focus(Id::new(("launcher-power-action", *i)))));
    let repeated_activation = menu.input(|i| {
        i.events.iter().any(|event| {
            matches!(
                event,
                Event::Key {
                    key: Key::Enter | Key::Space,
                    pressed: true,
                    repeat: true,
                    ..
                }
            )
        })
    });
    let keyboard_target = focused.and_then(|index| {
        menu.input(|i| {
            if i.key_pressed(Key::ArrowDown) {
                Some((index + 1) % 5)
            } else if i.key_pressed(Key::ArrowUp) {
                Some((index + 4) % 5)
            } else {
                None
            }
        })
    });
    for (i, (action, icon)) in [
        (PowerAction::Lock, Icon::Lock),
        (PowerAction::Sleep, Icon::Moon),
        (PowerAction::Shutdown, Icon::Power),
        (PowerAction::Restart, Icon::Restart),
        (PowerAction::SignOut, Icon::SignOut),
    ]
    .into_iter()
    .enumerate()
    {
        let r = Rect::from_min_size(
            rect.min + vec2(6.0, 6.0 + i as f32 * 30.0),
            vec2(rect.width() - 12.0, 30.0),
        );
        let response = menu.interact(r, Id::new(("launcher-power-action", i)), Sense::click());
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, action.label()));
        if response.hovered() {
            menu.painter().rect_filled(r, 5.0, p.border);
        }
        if response.has_focus() {
            focus_ring(menu.painter(), r, 5.0, p);
        }
        glyph(
            menu.painter(),
            pos2(r.left() + 15.0, r.center().y),
            icon,
            p.text,
        );
        fitted(
            menu.painter(),
            Rect::from_min_max(pos2(r.left() + 31.0, r.top()), r.max - vec2(3.0, 0.0)),
            action.label(),
            13.0,
            p.text,
        );
        // The opening click/keypress must never select a power operation.
        if !autofocus && !repeated_activation && response.clicked() {
            selected = Some(action);
        }
        if (autofocus && i == 0) || keyboard_target == Some(i) {
            response.request_focus();
        }
        response.on_hover_cursor(CursorIcon::PointingHand);
    }
    selected
}

/// Supported, opt-in app shortcuts and Windows system controls. This does
/// not enumerate private Explorer notification-area internals.
pub fn tray_panel(
    ui: &mut Ui,
    rect: Rect,
    light: bool,
    settings: &Settings,
    icons: &HashMap<String, TextureHandle>,
    state: &State<'_>,
    out: &mut Vec<Command>,
) {
    let (mut ui, p) = panel(ui, rect, light);
    p.apply_settings(&mut ui, light);
    panel_title(&mut ui, p, "System tray", 21.0);
    let bounds = rect.shrink(PANEL_PAD);
    let _ = scroll_body(&mut ui, bounds, 0.0, "dedicated-system-tray", |ui| {
        settings_card(ui, p, "System controls", |ui| {
            let network = if state.net.internet {
                "Connected"
            } else {
                "No internet reported"
            };
            let volume = if state.audio.available {
                format!("{}%", (state.audio.level * 100.0).round() as u8)
            } else {
                "Unavailable".into()
            };
            let (battery, _) = battery_label(state.power);
            for (name, detail, page) in [
                ("Network", network.to_owned(), Page::Wifi),
                ("Audio", volume, Page::Sound),
                ("Battery and quick controls", battery, Page::Quick),
                (
                    "Bluetooth",
                    if state.radios.bluetooth == Some(true) {
                        "On".into()
                    } else {
                        "Off / unavailable".into()
                    },
                    Page::Bluetooth,
                ),
            ] {
                if settings_nav_row(ui, p, &format!("{name} · {detail}"), NavIcon::Sliders) {
                    out.push(Command::View(page));
                }
            }
            if ui.button("Notification center").clicked() {
                out.push(Command::View(Page::Notifications));
            }
            if ui.button("Windows Quick Settings").clicked() {
                out.push(Command::Shortcut(&[0x5b, 0x41]));
            }
        });
        settings_card(ui, p, "App shortcuts", |ui| {
            for rule in settings
                .app_rules
                .iter()
                .filter(|r| r.tray_shortcut)
                .take(24)
            {
                let pin = settings
                    .pinned
                    .iter()
                    .find(|p| key_of(&p.path) == key_of(&rule.app));
                let name = pin
                    .map(|p| p.name.clone())
                    .unwrap_or_else(|| display_name(&rule.app));
                let args = pin.map(|p| p.args.clone()).unwrap_or_default();
                let (r, response) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
                response
                    .widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, name.as_str()));
                if response.hovered() {
                    ui.painter().rect_filled(r, 7.0, p.border);
                }
                if response.has_focus() {
                    focus_ring(ui.painter(), r, 7.0, p);
                }
                app_icon(
                    ui,
                    p,
                    Rect::from_center_size(pos2(r.left() + 17.0, r.center().y), vec2(24.0, 24.0)),
                    &name,
                    &rule.app,
                    icons,
                    settings.icon_shape,
                    out,
                );
                fitted(
                    ui.painter(),
                    Rect::from_min_max(pos2(r.left() + 35.0, r.top()), r.max - vec2(4.0, 0.0)),
                    &name,
                    13.0,
                    p.text,
                );
                if response.clicked() {
                    out.push(Command::Launch {
                        target: rule.app.clone(),
                        args,
                    });
                }
            }
            if !settings.app_rules.iter().any(|r| r.tray_shortcut) {
                msg(
                    ui,
                    p,
                    "Choose app shortcuts in Desktop & Dock → Dock Items.",
                );
            }
            if ui.button("Manage tray shortcuts").clicked() {
                out.push(Command::Settings);
            }
            if ui.button("Windows taskbar settings").clicked() {
                out.push(Command::Uri(uri::TASKBAR));
            }
        });
    });
}

// ---------------------------------------------------------------------------
// Detail pages (sound, accessibility, airplane, night light, display)
// ---------------------------------------------------------------------------

fn page_title(page: Page) -> &'static str {
    match page {
        Page::Sound => "Sound output",
        Page::Accessibility => "Accessibility",
        _ => "Display",
    }
}

/// `(title, shown shortcut, keys)` for the accessibility page.
const ACCESSIBILITY_SHORTCUTS: [(&str, &str, &[u16]); 4] = [
    (
        "Narrator",
        "Win + Ctrl + Enter",
        &[vk::LWIN, vk::CONTROL, vk::RETURN],
    ),
    ("Magnifier", "Win + +", &[vk::LWIN, vk::ADD]),
    (
        "On-screen keyboard",
        "Win + Ctrl + O",
        &[vk::LWIN, vk::CONTROL, vk::O],
    ),
    ("Live captions", "Win + Ctrl + L", LIVE_CAPTIONS),
];

#[allow(clippy::too_many_arguments)]
pub fn extra_panel(
    ui: &mut Ui,
    rect: Rect,
    light: bool,
    page: Page,
    state: State<'_>,
    outputs: &[AudioOutput],
    out: &mut Vec<Command>,
) {
    let (mut ui, p) = panel(ui, rect, light);
    header(&mut ui, p, page_title(page), out);
    ui.separator();
    let bounds = rect.shrink(PANEL_PAD);
    let _ = scroll_body(
        &mut ui,
        bounds,
        0.0,
        "extra-panel-scroll",
        |ui| match page {
            Page::Sound => sound_page(ui, p, &state, outputs, out),
            Page::Accessibility => {
                for (title, shortcut, keys) in ACCESSIBILITY_SHORTCUTS {
                    ui.horizontal(|ui| {
                        if ui.button(title).clicked() {
                            out.push(Command::Shortcut(keys));
                        }
                        msg(ui, p, shortcut);
                    });
                }
                if ui.button("More accessibility settings").clicked() {
                    out.push(Command::Uri(uri::ACCESSIBILITY));
                }
            }
            // `Display` and any page without a bespoke view of its own.
            _ => display_page(ui, p, &state, out),
        },
    );
}

fn sound_page(
    ui: &mut Ui,
    p: Palette,
    state: &State<'_>,
    outputs: &[AudioOutput],
    out: &mut Vec<Command>,
) {
    let mut v = (state.audio.level * 100.0).round().clamp(0.0, 100.0) as u8;
    let slider = Slider::new(&mut v, 0..=100).suffix("%").text("Volume");
    if ui.add_enabled(state.audio.available, slider).changed() {
        out.push(Command::Volume(v as f32 / 100.0));
    }
    let mute_label = if state.audio.muted { "Unmute" } else { "Mute" };
    if ui
        .add_enabled(state.audio.available, Button::new(mute_label))
        .clicked()
    {
        out.push(Command::Mute);
    }
    section(ui, p, "Available outputs");
    for device in outputs {
        let marker = if device.current { "●  " } else { "○  " };
        ui.label(format!("{marker}{}", device.name));
    }
    if outputs.is_empty() {
        msg(ui, p, "No output devices found.");
    }
    msg(ui, p, "Windows manages the system default output.");
    if ui.button("Change output in Windows").clicked() {
        out.push(Command::Uri(uri::SOUND));
    }
}

fn display_page(ui: &mut Ui, p: Palette, state: &State<'_>, out: &mut Vec<Command>) {
    if let Some(mut v) = state.brightness {
        let slider = Slider::new(&mut v, 0..=100).suffix("%").text("Brightness");
        if ui.add(slider).changed() {
            out.push(Command::Brightness(v));
        }
    } else {
        msg(
            ui,
            p,
            "This display does not expose hardware brightness control. External monitors may require DDC/CI to be enabled in their own menu.",
        );
    }
    if ui.button("More display settings").clicked() {
        out.push(Command::Uri(uri::DISPLAY));
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// Press and release the primary button at `position`, one frame each.
    fn click(position: Pos2, mut frame: impl FnMut(Vec<Event>)) {
        let button = |pressed| Event::PointerButton {
            pos: position,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(vec![Event::PointerMoved(position), button(true)]);
        frame(vec![button(false)]);
    }

    #[test]
    fn launcher_refresh_button_is_click_only_in_both_themes() {
        for light in [false, true] {
            for loading in [false, true] {
                let ctx = Context::default();
                let screen = Rect::from_min_size(Pos2::ZERO, vec2(418.0, 80.0));
                let mut activated = 0;
                let mut frame = |events: Vec<Event>, enabled: bool| {
                    let mut button = Rect::NOTHING;
                    let mut hovered = false;
                    let mut pressed = false;
                    let _ = ctx.run(
                        RawInput {
                            screen_rect: Some(screen),
                            events,
                            ..Default::default()
                        },
                        |ctx| {
                            CentralPanel::default()
                                .frame(Frame::none())
                                .show(ctx, |ui| {
                                    if !enabled {
                                        ui.disable();
                                    }
                                    let response = launcher_header(
                                        ui,
                                        Palette::for_settings(light, true),
                                        loading,
                                        true,
                                    );
                                    button = response.rect;
                                    hovered = response.hovered();
                                    pressed = response.is_pointer_button_down_on();
                                    if response.clicked() {
                                        activated += 1;
                                    }
                                });
                        },
                    );
                    (button, activated, hovered, pressed)
                };

                let (button, count, _, _) = frame(vec![], true);
                assert_eq!(count, 0);
                assert!(screen.contains_rect(button));
                assert!((button.width() - 34.0).abs() < 0.5);
                assert!((button.right() - screen.right()).abs() < 0.5);
                let pos = button.center();
                assert_eq!(frame(vec![Event::PointerMoved(pos)], true).1, 0);
                let event = |pressed| Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                };
                let down = frame(vec![Event::PointerMoved(pos), event(true)], true);
                assert_eq!(down.1, 0, "light={light}, loading={loading}, down={down:?}");
                let up = frame(vec![event(false)], true);
                assert_eq!(
                    up.1, 1,
                    "light={light}, loading={loading}, click={pos:?}, down={down:?}, up={up:?}"
                );
                assert_eq!(frame(vec![], true).1, 1);

                // A disabled launcher (e.g. its modal power menu is open)
                // must not dispatch the refresh action.
                frame(vec![], false);
                click(pos, |events| {
                    frame(events, false);
                });
                assert_eq!(frame(vec![], false).1, 1);
            }
        }
    }

    #[test]
    fn launcher_power_button_is_click_only_in_both_themes() {
        for light in [false, true] {
            let ctx = Context::default();
            let mut commands = Vec::new();
            let screen = Rect::from_min_size(Pos2::ZERO, vec2(418.0, 80.0));
            let frame = |events: Vec<Event>, commands: &mut Vec<Command>| {
                let mut button = Rect::NOTHING;
                let _ = ctx.run(
                    RawInput {
                        screen_rect: Some(screen),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        CentralPanel::default()
                            .frame(Frame::none())
                            .show(ctx, |ui| {
                                button = launcher_footer(ui, Palette::new(light), commands);
                            });
                    },
                );
                button
            };
            let r = frame(vec![], &mut commands);
            assert!(commands.is_empty());
            frame(vec![Event::PointerMoved(r.center())], &mut commands);
            assert!(commands.is_empty());
            click(r.center(), |events| {
                frame(events, &mut commands);
            });
            assert!(matches!(commands.as_slice(), [Command::PowerMenu]));
        }
    }

    #[test]
    fn launcher_power_popover_fits_and_requires_an_explicit_selection() {
        use crate::platform::power::PowerAction;

        let bounds = Rect::from_min_size(pos2(10.0, 10.0), vec2(420.0, 500.0));
        let button = Rect::from_min_size(pos2(396.0, 472.0), vec2(34.0, 32.0));
        let rect = launcher_power_rect(bounds, button).expect("normal launcher fits");
        assert!(bounds.contains_rect(rect));
        assert!(rect.bottom() < button.top());
        let small = Rect::from_min_size(pos2(10.0, 450.0), vec2(420.0, 60.0));
        assert!(launcher_power_rect(small, button).is_none());

        for light in [false, true] {
            let ctx = Context::default();
            let mut actions = Vec::new();
            let mut frame = |events, autofocus| {
                let output = ctx.run(
                    RawInput {
                        screen_rect: Some(bounds),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        CentralPanel::default()
                            .frame(Frame::none())
                            .show(ctx, |ui| {
                                if let Some(action) = launcher_power_popup(
                                    ui,
                                    Palette::for_settings(light, true),
                                    rect,
                                    autofocus,
                                ) {
                                    actions.push(action);
                                }
                            });
                    },
                );
                super::panel_regressions::check_paint_bounds(&ctx, output, rect);
            };
            frame(vec![], true);
            let lock = rect.min + vec2(40.0, 21.0);
            frame(vec![Event::PointerMoved(lock)], false);
            click(lock, |events| frame(events, false));
            assert_eq!(actions, vec![PowerAction::Lock]);
        }
    }

    #[test]
    fn launcher_modal_dismissal_does_not_activate_underlying_controls() {
        let ctx = Context::default();
        let rect = Rect::from_min_size(pos2(10.0, 10.0), vec2(LAUNCHER_WIDTH, LAUNCHER_HEIGHT));
        let mut input = PanelInput {
            power_menu_open: true,
            ..Default::default()
        };
        let mut commands = Vec::new();
        let mut frame = |events| {
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(rect.expand(10.0)),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default()
                        .frame(Frame::none())
                        .show(ctx, |ui| {
                            launcher(
                                ui,
                                rect,
                                false,
                                &[],
                                &FileSearchResult::default(),
                                &[],
                                &Settings::default(),
                                &HashMap::new(),
                                &mut input,
                                false,
                                None,
                                &mut commands,
                            );
                        });
                },
            );
        };
        frame(vec![]);
        // The refresh hit lies outside the menu, above the scrollable content.
        let refresh = pos2(
            rect.right() - PANEL_PAD - 16.0,
            rect.top() + PANEL_PAD + 15.0,
        );
        click(refresh, &mut frame);
        assert!(!input.power_menu_open);
        assert!(
            commands
                .iter()
                .all(|cmd| matches!(cmd, Command::RequestIcon(_))),
            "unexpected commands: {commands:?}"
        );
    }

    #[test]
    fn recent_kind_uses_known_metadata_without_guessing_unknown_targets() {
        use crate::platform::dock_extras::Entry;

        let mut entry = Entry {
            path: PathBuf::from("Recent/file.lnk"),
            name: "example.ZIP".to_owned(),
            folder: false,
        };
        assert_eq!(recent_kind(&entry), ("ZIP archive", true));
        entry.name = "Downloads".to_owned();
        assert_eq!(recent_kind(&entry), ("Recent item", false));
        entry.folder = true;
        assert_eq!(recent_kind(&entry), ("Folder", false));
    }

    fn simulate_quick(ctx: &Context, events: Vec<Event>, commands: &mut Vec<Command>, light: bool) {
        simulate_quick_with_switches(ctx, events, commands, light, Default::default());
    }

    fn simulate_quick_with_switches(
        ctx: &Context,
        events: Vec<Event>,
        commands: &mut Vec<Command>,
        light: bool,
        switches: crate::platform::native_quick::Switches,
    ) {
        let rect = Rect::from_min_size(pos2(10., 10.), vec2(QUICK_WIDTH, QUICK_HEIGHT));
        let battery = PowerState::from_win32(8, 78, 1, 0, u32::MAX);
        let audio = AudioState {
            level: 0.54321,
            muted: false,
            device: "Test speakers".into(),
            available: true,
        };
        let net = NetState {
            ssid: Some("Test network".into()),
            signal: 78,
            internet: true,
        };
        let radios = RadioSnapshot {
            bluetooth: Some(true),
            wifi: Some(true),
            connected: vec!["Test speaker".into()],
        };
        let output = ctx.run(
            RawInput {
                screen_rect: Some(rect.expand(10.)),
                events,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default()
                    .frame(Frame::none())
                    .show(ctx, |ui| {
                        quick(
                            ui,
                            rect,
                            State {
                                power: &battery,
                                audio: &audio,
                                net: &net,
                                radios: &radios,
                                native_switches: switches,
                                brightness: Some(70),
                                health: None,
                                notice: None,
                                light,
                            },
                            commands,
                        );
                    });
            },
        );
        assert!(!ctx
            .tessellate(output.shapes, output.pixels_per_point)
            .is_empty());
    }

    #[test]
    fn settings_switch_changes_only_on_click_and_respects_disabled() {
        let ctx = Context::default();
        let mut value = false;
        let mut frame = |events: Vec<Event>, enabled: bool| {
            let mut hit = Rect::NOTHING;
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(500., 200.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        ui.add_enabled_ui(enabled, |ui| {
                            hit = settings_switch(ui, Palette::new(false), &mut value, "Test").rect;
                        });
                    });
                },
            );
            hit
        };
        let hit = frame(vec![], true);
        click(hit.center(), |events| {
            frame(events, true);
        });
        click(hit.center(), |events| {
            frame(events, false);
        });
        drop(frame);
        assert!(value);
    }

    #[test]
    fn individual_switch_reset_leaves_other_preferences_unchanged() {
        let ctx = Context::default();
        let mut settings = Settings {
            show_clock: !factory_settings().show_clock,
            opacity: 71,
            ..Settings::default()
        };
        let mut frame = |events: Vec<Event>| {
            let mut hit = Rect::NOTHING;
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(500.0, 200.0))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        hit = resettable_switch(
                            ui,
                            Palette::new(false),
                            &mut settings.show_clock,
                            factory_settings().show_clock,
                            "Show clock",
                        )
                        .rect;
                    });
                },
            );
            hit
        };
        let hit = frame(vec![]);
        // The native Reset button is the next item, outside the switch hit box.
        click(pos2(hit.right() + 23.0, hit.center().y), |events| {
            frame(events);
        });
        drop(frame);
        assert_eq!(settings.show_clock, factory_settings().show_clock);
        assert_eq!(settings.opacity, 71);
    }

    #[test]
    fn rendering_never_changes_system_settings() {
        for light in [true, false] {
            let ctx = Context::default();
            let mut commands = vec![];
            simulate_quick(&ctx, vec![], &mut commands, light);
            assert!(commands.is_empty(), "{commands:?}");
        }
    }

    #[test]
    fn inline_media_controls_have_distinct_hit_targets_and_respect_capabilities() {
        use crate::platform::media::{Action, NowPlaying};
        let rect = Rect::from_min_size(pos2(10., 10.), vec2(260.0, 48.0));
        let layout = MediaLayout::new(rect).unwrap();
        for r in [
            layout.artwork,
            layout.title,
            layout.artist,
            layout.previous,
            Some(layout.play_pause),
            layout.next,
        ]
        .into_iter()
        .flatten()
        {
            assert!(rect.contains_rect(r));
        }
        assert!(!layout.previous.unwrap().intersects(layout.play_pause));
        assert!(!layout.next.unwrap().intersects(layout.play_pause));
        let ctx = Context::default();
        let mut media = NowPlaying {
            title: "A very long song title ".repeat(20),
            artist: "Artist".into(),
            source_name: "Spotify".into(),
            source_id: "Spotify.exe".into(),
            can_previous: true,
            can_play_pause: true,
            can_next: false,
            ..Default::default()
        };
        let mut actions = Vec::new();
        let draw = |events, media: &NowPlaying, actions: &mut Vec<MediaStripAction>| {
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(rect.expand(10.)),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default()
                        .frame(Frame::none())
                        .show(ctx, |ui| {
                            if let Some(action) = media_strip(ui, rect, false, media, None) {
                                actions.push(action);
                            }
                        });
                },
            );
        };
        draw(vec![], &media, &mut actions);
        assert!(actions.is_empty());
        assert!(layout.artwork.is_none());
        let title = layout.title.unwrap().center();
        let artist = layout.artist.unwrap().center();
        let open = layout.open_area().unwrap();
        assert!(open.contains(title) && open.contains(artist));
        for position in [title, artist, open.center()] {
            click(position, |events| draw(events, &media, &mut actions));
            assert_eq!(actions, [MediaStripAction::OpenSource]);
            actions.clear();
            let right = |pressed| Event::PointerButton {
                pos: position,
                button: PointerButton::Secondary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            draw(
                vec![Event::PointerMoved(position), right(true)],
                &media,
                &mut actions,
            );
            draw(vec![right(false)], &media, &mut actions);
            assert!(
                actions.is_empty(),
                "right-click must only move the dock player"
            );
        }
        // A video in a browser pops out from its icon; the text still opens the app.
        let video = NowPlaying {
            source_id: "Chrome".into(),
            kind: crate::media_kind::Kind::Video,
            ..media.clone()
        };
        let song = NowPlaying {
            kind: crate::media_kind::Kind::Music,
            ..video.clone()
        };
        let mut video_layout = MediaLayout::new(rect).unwrap();
        let cover = video_layout.reserve_pip(rect).unwrap().center();
        for (media, position, expected) in [
            (&video, cover, MediaStripAction::PictureInPicture),
            (&video, title, MediaStripAction::OpenSource),
            (&song, cover, MediaStripAction::OpenSource),
        ] {
            draw(vec![], media, &mut actions); // lay out before clicking
            click(position, |events| draw(events, media, &mut actions));
            assert_eq!(actions, [expected]);
            actions.clear();
        }
        click(layout.previous.unwrap().center(), |events| {
            draw(events, &media, &mut actions)
        });
        click(layout.play_pause.center(), |events| {
            draw(events, &media, &mut actions)
        });
        click(layout.next.unwrap().center(), |events| {
            draw(events, &media, &mut actions)
        });
        assert_eq!(
            actions,
            [
                MediaStripAction::Transport(Action::Previous),
                MediaStripAction::Transport(Action::Play),
            ]
        );
        media.playing = true;
        media.can_next = true;
        actions.clear();
        draw(vec![], &media, &mut actions);
        assert!(actions.is_empty());
        click(layout.play_pause.center(), |events| {
            draw(events, &media, &mut actions)
        });
        click(layout.next.unwrap().center(), |events| {
            draw(events, &media, &mut actions)
        });
        assert_eq!(
            actions,
            [
                MediaStripAction::Transport(Action::Pause),
                MediaStripAction::Transport(Action::Next),
            ]
        );
        actions.clear();
        media.source_id.clear();
        draw(vec![], &media, &mut actions);
        click(title, |events| draw(events, &media, &mut actions));
        assert!(
            actions.is_empty(),
            "unknown source must not emit an open action"
        );
    }

    #[test]
    fn media_strip_compacts_without_overlap() {
        for height in [28.0, 48.0, 86.0] {
            for room in [52.0, 144.0, 268.0] {
                let reserved = media_slot_width(room, 115.0, height);
                let rect = Rect::from_min_size(Pos2::ZERO, vec2(reserved - 8.0, height));
                let layout = MediaLayout::new(rect).unwrap();
                assert!(!media_strip_has_cover(rect));
                if let Some(open) = layout.open_area() {
                    assert!(rect.contains_rect(open));
                    for control in [layout.previous, Some(layout.play_pause), layout.next]
                        .into_iter()
                        .flatten()
                    {
                        assert!(
                            !open.intersects(control),
                            "media details must not intercept playback"
                        );
                    }
                }
                let parts: Vec<Rect> = [
                    layout.artwork,
                    layout.title,
                    layout.artist,
                    layout.previous,
                    Some(layout.play_pause),
                    layout.next,
                ]
                .into_iter()
                .flatten()
                .collect();
                for (i, r) in parts.iter().enumerate() {
                    assert!(r.is_positive() && rect.contains_rect(*r));
                    for other in &parts[i + 1..] {
                        assert!(!r.intersects(*other));
                    }
                }
            }
        }
        assert_eq!(media_slot_width(51.0, 100.0, 48.0), 0.0);
        assert_eq!(media_slot_width(143.0, 100.0, 48.0), 52.0);
    }

    #[test]
    fn adaptive_media_width_measures_metadata_and_respects_icon_budget() {
        use crate::platform::media::NowPlaying;
        let ctx = Context::default();
        let mut short = MediaTextWidths::default();
        let mut long = MediaTextWidths::default();
        let _ = ctx.run(RawInput::default(), |ctx| {
            short = measure_media_text(
                ctx,
                &NowPlaying {
                    title: "Hi".into(),
                    artist: "A".into(),
                    source_name: "Spotify".into(),
                    ..Default::default()
                },
            );
            long = measure_media_text(
                ctx,
                &NowPlaying {
                    title: "This is a very long song title that needs additional room".into(),
                    artist: "A long artist name".into(),
                    source_name: "Spotify".into(),
                    ..Default::default()
                },
            );
        });
        assert!(long.dock_title > short.dock_title && long.topbar > short.topbar);
        let small = media_slot_width(1000.0, short.dock_title.max(short.dock_artist), 48.0);
        let large = media_slot_width(1000.0, long.dock_title.max(long.dock_artist), 48.0);
        assert!(large > small && large <= MEDIA_MAX_SLOT);

        for room in (0..1000).step_by(3) {
            for count in [0, 1, 4, 20, 100] {
                let budget = media_room_for_icons(room as f32, 58.0, count);
                for text in [0.0, 40.0, 160.0, 1000.0] {
                    for height in [26.0, 48.0, 86.0] {
                        let width = media_slot_width(budget, text, height);
                        assert!(width >= 0.0 && width <= budget && width <= MEDIA_MAX_SLOT);
                        if room as f32 >= count as f32 * 58.0 + 52.0 {
                            assert!(width + count as f32 * 58.0 <= room as f32);
                        }
                        if width > 0.0 {
                            let rect =
                                Rect::from_min_size(Pos2::ZERO, vec2(width - MEDIA_GAP, height));
                            let layout = MediaLayout::new(rect).unwrap();
                            if let Some(open) = layout.open_area() {
                                assert!(rect.contains_rect(open));
                                for control in
                                    [layout.previous, Some(layout.play_pause), layout.next]
                                        .into_iter()
                                        .flatten()
                                {
                                    assert!(!open.intersects(control));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn glass_panel_keeps_design_alpha_and_unavailable_levels_emit_nothing() {
        for light in [false, true] {
            for native in [false, true] {
                let ctx = Context::default();
                let rect = Rect::from_min_size(pos2(10., 10.), vec2(QUICK_WIDTH, QUICK_HEIGHT));
                let layout = QuickLayout::new(rect);
                let mut commands = Vec::new();
                let mut frame = |events| {
                    let output = ctx.run(
                        RawInput {
                            screen_rect: Some(rect.expand(10.)),
                            events,
                            ..Default::default()
                        },
                        |ctx| {
                            CentralPanel::default()
                                .frame(Frame::none())
                                .show(ctx, |ui| {
                                    quick_with_media(
                                        ui,
                                        rect,
                                        State {
                                            power: &PowerState::default(),
                                            audio: &AudioState::default(),
                                            net: &NetState::default(),
                                            radios: &RadioSnapshot::default(),
                                            native_switches: Default::default(),
                                            brightness: None,
                                            health: None,
                                            notice: None,
                                            light,
                                        },
                                        native,
                                        false,
                                        None,
                                        None,
                                        &mut commands,
                                    );
                                });
                        },
                    );
                    let shell = output
                        .shapes
                        .iter()
                        .find_map(|s| match &s.shape {
                            Shape::Rect(r) if r.rect == rect && r.fill != Color32::TRANSPARENT => {
                                Some(r)
                            }
                            _ => None,
                        })
                        .expect("Control Center shell");
                    assert_eq!(shell.fill.a(), if native { 89 } else { 250 });
                    assert_eq!(shell.rounding, Rounding::same(QUICK_RADIUS));
                };
                frame(vec![]);
                for row in [0, 1] {
                    click(layout.slider_rect(row).center(), &mut frame);
                }
                click(layout.leading_button(1).center(), &mut frame);
                assert!(
                    commands.is_empty(),
                    "Unavailable controls emitted {commands:?}"
                );
            }
        }
    }

    #[test]
    fn bluetooth_and_sound_controls_emit_real_commands() {
        let ctx = Context::default();
        let mut commands = vec![];
        simulate_quick(&ctx, vec![], &mut commands, false);
        let layout = QuickLayout::new(Rect::from_min_size(
            pos2(10., 10.),
            vec2(QUICK_WIDTH, QUICK_HEIGHT),
        ));
        click(
            layout.tile_rect(1, 0).left_center() + vec2(40., 0.),
            |events| simulate_quick(&ctx, events, &mut commands, false),
        );
        assert!(matches!(commands.as_slice(), [Command::Bluetooth(false)]));
        commands.clear();
        click(layout.leading_button(1).center(), |events| {
            simulate_quick(&ctx, events, &mut commands, false)
        });
        assert!(matches!(commands.as_slice(), [Command::Mute]));
        for (row, page) in [(0, Page::Display), (1, Page::Sound)] {
            commands.clear();
            click(layout.trailing_button(row).center(), |events| {
                simulate_quick(&ctx, events, &mut commands, false)
            });
            assert!(matches!(commands.as_slice(), [Command::View(found)] if *found == page));
        }
    }

    #[test]
    fn control_center_keeps_the_proportions_of_its_design() {
        // Positions in the 590 by 711 design, scaled to the panel's width.
        let scale = QUICK_WIDTH / 590.0;
        let l = QuickLayout::new(Rect::from_min_size(
            Pos2::ZERO,
            vec2(QUICK_WIDTH, QUICK_HEIGHT),
        ));
        assert_eq!(l.height(), QUICK_HEIGHT);
        for (found, design) in [
            (l.tile_rect(0, 0), [45., 122., 289., 226.]),
            (l.tile_rect(0, 1), [309., 122., 553., 226.]),
            (l.tile_rect(1, 0), [45., 252., 289., 356.]),
            (l.tile_rect(1, 1), [309., 252., 553., 356.]),
            (l.slider_card(0), [45., 403., 553., 507.]),
            (l.slider_card(1), [45., 541., 553., 645.]),
        ] {
            let found = [found.left(), found.top(), found.right(), found.bottom()];
            for (a, b) in found.into_iter().zip(design) {
                assert!((a - b * scale).abs() < 2.0, "{a} instead of {}", b * scale);
            }
        }
    }

    #[test]
    fn custom_quick_controls_compact_without_overlapping() {
        for w in [280.0, 366.0] {
            let settings = Settings {
                cc_airplane: false,
                cc_night_light: false,
                cc_display: false,
                ..Settings::default()
            };
            let l = QuickLayout::with_settings(
                Rect::from_min_size(Pos2::ZERO, vec2(w, 500.0)),
                &settings,
            );
            assert!(l.height() < QuickLayout::height_for_width(w));
            assert!(l.slider_card(1).top() > l.tile_rect(1, 0).bottom());
            assert!(l.slider_card(1).bottom() < l.height());
        }
    }

    #[test]
    fn buttons_emit_real_action_commands() {
        let ctx = Context::default();
        let mut commands = vec![];
        simulate_quick(&ctx, vec![], &mut commands, false);
        let lay = QuickLayout::new(Rect::from_min_size(
            pos2(10., 10.),
            vec2(QUICK_WIDTH, QUICK_HEIGHT),
        ));
        click(
            lay.tile_rect(0, 0).left_center() + vec2(40.0, 0.0),
            |events| simulate_quick(&ctx, events, &mut commands, false),
        );
        assert!(matches!(commands.as_slice(), [Command::Wifi(false)]));
    }

    #[test]
    fn airplane_and_night_light_use_supported_actions_only() {
        use crate::platform::native_quick::{Switch, Switches};
        let rect = Rect::from_min_size(pos2(10., 10.), vec2(QUICK_WIDTH, QUICK_HEIGHT));
        let lay = QuickLayout::new(rect);
        for (col, which) in [(0, Switch::Airplane), (1, Switch::NightLight)] {
            let ctx = Context::default();
            let mut commands = vec![];
            simulate_quick(&ctx, vec![], &mut commands, false);
            click(lay.tile_rect(col, 1).center(), |events| {
                simulate_quick(&ctx, events, &mut commands, false)
            });
            assert!(matches!(commands.as_slice(),[Command::ToggleNative(found)] if *found==which));

            commands.clear();
            let ctx = Context::default();
            let switches = Switches {
                airplane: Some(false),
                night_light: Some(true),
                pending: None,
            };
            simulate_quick_with_switches(&ctx, vec![], &mut commands, false, switches);
            click(lay.tile_rect(col, 1).center(), |events| {
                simulate_quick_with_switches(&ctx, events, &mut commands, false, switches)
            });
            assert!(matches!(commands.as_slice(),[Command::ToggleNative(found)] if *found==which));
        }
    }

    #[test]
    fn airplane_settings_arrow_is_explicit() {
        let rect = Rect::from_min_size(pos2(10., 10.), vec2(QUICK_WIDTH, QUICK_HEIGHT));
        let lay = QuickLayout::new(rect);
        let ctx = Context::default();
        let mut commands = vec![];
        simulate_quick(&ctx, vec![], &mut commands, false);
        click(
            lay.tile_rect(0, 1).right_center() - vec2(TILE_DETAIL_W / 2.0, 0.0),
            |events| simulate_quick(&ctx, events, &mut commands, false),
        );
        assert!(matches!(commands.as_slice(), [Command::Uri(value)] if *value == uri::AIRPLANE));
    }

    #[test]
    fn compact_control_center_layout_has_no_overlapping_modules_or_hit_targets() {
        for width in [200., 260., 329., 330., QUICK_WIDTH, 418.] {
            let base_height = QuickLayout::height_for_width(width);
            let panel = Rect::from_min_size(
                pos2(10., 10.),
                vec2(width, base_height + QUICK_MEDIA_HEIGHT),
            );
            let l = QuickLayout::new(panel);
            let modules = [
                l.tile_rect(0, 0).union(l.tile_rect(1, 0)),
                l.tile_rect(0, 1),
                l.tile_rect(1, 1),
                l.slider_card(0),
                l.slider_card(1),
                l.media_rect(panel),
            ];
            for (i, r) in modules.iter().enumerate() {
                assert!(r.is_positive() && panel.contains_rect(*r), "{width}: {r:?}");
                for other in &modules[i + 1..] {
                    assert!(
                        !r.intersect(*other).is_positive(),
                        "{width}: {r:?} & {other:?}"
                    );
                }
            }
            for row in [0, 1] {
                let card = l.slider_card(row);
                let controls = [
                    l.leading_button(row),
                    l.slider_rect(row),
                    l.trailing_button(row),
                ];
                for (i, r) in controls.iter().enumerate() {
                    assert!(card.contains_rect(*r));
                    for other in &controls[i + 1..] {
                        assert!(!r.intersect(*other).is_positive());
                    }
                }
            }
        }
    }

    #[test]
    fn control_center_settings_and_sliders_emit_commands_only_on_click() {
        let ctx = Context::default();
        let mut commands = Vec::new();
        let l = QuickLayout::new(Rect::from_min_size(
            pos2(10., 10.),
            vec2(QUICK_WIDTH, QUICK_HEIGHT),
        ));
        simulate_quick(&ctx, vec![], &mut commands, true);
        let header = l.header();
        click(pos2(header.right() - 12., header.center().y), |events| {
            simulate_quick(&ctx, events, &mut commands, true)
        });
        assert!(matches!(commands.as_slice(), [Command::Settings]));
        commands.clear();
        for (row, expected) in [(0, 20u8), (1, 80u8)] {
            let slider = l.slider_rect(row);
            let x = slider.left()
                + KNOB_RADIUS
                + (slider.width() - 2. * KNOB_RADIUS) * expected as f32 / 100.;
            let at = pos2(x, slider.center().y);
            let ctx = Context::default();
            simulate_quick(&ctx, vec![], &mut commands, true);
            simulate_quick(&ctx, vec![Event::PointerMoved(at)], &mut commands, true);
            assert!(commands.is_empty());
            click(at, |events| {
                simulate_quick(&ctx, events, &mut commands, true)
            });
            assert!(!commands.is_empty());
            assert!(
                commands.iter().all(|cmd| match (row, cmd) {
                    (0, Command::Brightness(n)) => n.abs_diff(expected) <= 1,
                    (1, Command::Volume(n)) => ((n * 100.) - expected as f32).abs() <= 1.,
                    _ => false,
                }),
                "{commands:?}"
            );
            commands.clear();
        }
    }

    #[test]
    fn quick_panel_paint_remains_clipped_in_both_themes() {
        for light in [false, true] {
            for size in [
                vec2(QUICK_WIDTH, QUICK_HEIGHT + QUICK_MEDIA_HEIGHT),
                vec2(250., 220.),
            ] {
                let ctx = Context::default();
                let rect = Rect::from_min_size(pos2(10., 10.), size);
                let audio = AudioState::default();
                let net = NetState::default();
                let radios = RadioSnapshot::default();
                let power = PowerState::default();
                let mut commands = Vec::new();
                let output = ctx.run(
                    RawInput {
                        screen_rect: Some(rect.expand(10.)),
                        ..Default::default()
                    },
                    |ctx| {
                        CentralPanel::default()
                            .frame(Frame::none())
                            .show(ctx, |ui| {
                                let _ = quick_with_media(
                                    ui,
                                    rect,
                                    State {
                                        power: &power,
                                        audio: &audio,
                                        net: &net,
                                        radios: &radios,
                                        native_switches: Default::default(),
                                        brightness: None,
                                        health: None,
                                        notice: None,
                                        light,
                                    },
                                    false,
                                    true,
                                    None,
                                    None,
                                    &mut commands,
                                );
                            });
                    },
                );
                super::panel_regressions::check_paint_bounds(&ctx, output, rect);
                assert!(commands.is_empty());
            }
        }
    }

    #[test]
    fn details_arrows_open_custom_pages() {
        let ctx = Context::default();
        let mut commands = vec![];
        simulate_quick(&ctx, vec![], &mut commands, false);
        let lay = QuickLayout::new(Rect::from_min_size(
            pos2(10., 10.),
            vec2(QUICK_WIDTH, QUICK_HEIGHT),
        ));
        for (position, page) in [
            (
                lay.tile_rect(0, 0).right_center() - vec2(TILE_DETAIL_W / 2.0, 0.0),
                Page::Wifi,
            ),
            (
                lay.tile_rect(1, 0).right_center() - vec2(TILE_DETAIL_W / 2.0, 0.0),
                Page::Bluetooth,
            ),
        ] {
            commands.clear();
            click(position, |events| {
                simulate_quick(&ctx, events, &mut commands, false)
            });
            assert!(
                commands
                    .iter()
                    .any(|c| matches!(c, Command::View(found) if *found == page)),
                "{commands:?}"
            );
            assert!(!commands.iter().any(|c| matches!(c, Command::Uri(_))));
        }
    }

    #[test]
    fn short_quick_panel_scrolls_without_emitting_commands() {
        let ctx = Context::default();
        let rect = Rect::from_min_size(pos2(10., 10.), vec2(WIDTH, 250.));
        let power = PowerState::default();
        let audio = AudioState::default();
        let net = NetState::default();
        let radios = RadioSnapshot::default();
        let mut commands = vec![];
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(rect.expand(10.)),
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default()
                    .frame(Frame::none())
                    .show(ctx, |ui| {
                        quick(
                            ui,
                            rect,
                            State {
                                power: &power,
                                audio: &audio,
                                net: &net,
                                radios: &radios,
                                native_switches: Default::default(),
                                brightness: None,
                                health: Some(91),
                                notice: Some("Brightness is not available on this display"),
                                light: false,
                            },
                            &mut commands,
                        );
                    });
            },
        );
        assert!(commands.is_empty(), "{commands:?}");
    }

    #[test]
    fn preferences_render_without_saving() {
        let ctx = Context::default();
        let rect = Rect::from_min_size(pos2(10., 10.), vec2(WIDTH, SETTINGS_HEIGHT));
        let mut commands = vec![];
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(rect.expand(10.)),
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default()
                    .frame(Frame::none())
                    .show(ctx, |ui| {
                        preferences(
                            ui,
                            rect,
                            &Settings::default(),
                            false,
                            2,
                            false,
                            None,
                            &UpdateStatus::Idle,
                            &mut commands,
                        )
                    });
            },
        );
        assert!(commands.is_empty(), "{commands:?}");
    }

    #[test]
    fn settings_navigation_order_and_descriptions() {
        for tab in SettingsTab::ALL {
            assert!(!tab.label().trim().is_empty());
            assert!(!tab.description().trim().is_empty());
            assert!(settings_search_route(tab, tab.label()));
        }
        assert_eq!(SettingsTab::default(), SettingsTab::ALL[0]);
    }

    #[test]
    fn every_settings_tab_renders_without_saving() {
        for tab in SettingsTab::ALL {
            let ctx = Context::default();
            ctx.data_mut(|d| d.insert_temp(Id::new("desktopui_settings_tab"), tab));
            let rect = Rect::from_min_size(pos2(10., 10.), vec2(WIDTH, SETTINGS_HEIGHT));
            let mut commands = vec![];
            for _ in 0..2 {
                let _ = ctx.run(
                    RawInput {
                        screen_rect: Some(rect.expand(10.)),
                        ..Default::default()
                    },
                    |ctx| {
                        CentralPanel::default()
                            .frame(Frame::none())
                            .show(ctx, |ui| {
                                preferences(
                                    ui,
                                    rect,
                                    &Settings::default(),
                                    true,
                                    3,
                                    true,
                                    Some("Saved"),
                                    &UpdateStatus::Current,
                                    &mut commands,
                                )
                            });
                    },
                );
            }
            assert!(commands.is_empty(), "{tab:?}: {commands:?}");
        }
    }

    #[test]
    fn native_settings_renders_every_tab_in_both_themes_without_commands() {
        for light in [false, true] {
            for size in [vec2(480.0, 370.0), vec2(600.0, 400.0), vec2(920.0, 650.0)] {
                for mut tab in SettingsTab::ALL {
                    let ctx = Context::default();
                    let mut commands = Vec::new();
                    let settings = Settings::default();
                    for _ in 0..2 {
                        let _ = ctx.run(
                            RawInput {
                                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                                ..Default::default()
                            },
                            |ctx| {
                                settings_window(
                                    ctx,
                                    &settings,
                                    light,
                                    2,
                                    false,
                                    None,
                                    &UpdateStatus::Current,
                                    &mut tab,
                                    &mut commands,
                                );
                            },
                        );
                    }
                    assert!(commands.is_empty(), "{tab:?} {light}: {commands:?}");
                }
            }
        }
    }

    #[test]
    fn contextual_settings_link_is_consumed_once() {
        let ctx = Context::default();
        ctx.data_mut(|d| d.insert_temp(Id::new("settings-search"), "taskbar".to_owned()));
        open_settings_link(&ctx, SettingsTab::Appearance, DesktopPage::Display);
        assert_eq!(take_settings_link(&ctx), Some(SettingsTab::Appearance));
        assert_eq!(take_settings_link(&ctx), None);
        assert_eq!(
            ctx.data_mut(|d| d.get_temp::<DesktopPage>(Id::new(SettingsTab::Appearance.id()))),
            Some(DesktopPage::Display)
        );
        assert_eq!(
            ctx.data_mut(|d| d.get_temp::<String>(Id::new("settings-search"))),
            Some(String::new())
        );
    }

    #[test]
    fn redesigned_settings_subpages_render_without_dispatching_commands() {
        let pages: Vec<(SettingsTab, &str)> = catalog::GENERAL
            .iter()
            .map(|entry| (SettingsTab::System, entry.label))
            .chain(
                catalog::DESKTOP
                    .iter()
                    .map(|entry| (SettingsTab::Appearance, entry.label)),
            )
            .chain(
                catalog::UPDATES
                    .iter()
                    .map(|entry| (SettingsTab::Updates, entry.label)),
            )
            .chain(
                catalog::ABOUT
                    .iter()
                    .map(|entry| (SettingsTab::About, entry.label)),
            )
            .collect();
        for light in [true, false] {
            for classic in [true, false] {
                for size in [vec2(480.0, 420.0), vec2(1000.0, 750.0)] {
                    for &(category, name) in &pages {
                        let ctx = Context::default();
                        let mut tab = category;
                        route_settings_search(&ctx, tab, name);
                        let settings = Settings {
                            classic_settings_ui: classic,
                            ..Settings::default()
                        };
                        let mut commands = Vec::new();
                        let _ = ctx.run(
                            RawInput {
                                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                                ..Default::default()
                            },
                            |ctx| {
                                settings_window(
                                    ctx,
                                    &settings,
                                    light,
                                    1,
                                    false,
                                    None,
                                    &UpdateStatus::Current,
                                    &mut tab,
                                    &mut commands,
                                )
                            },
                        );
                        assert!(
                            commands.is_empty(),
                            "{name}, light={light}, classic={classic}: {commands:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn reset_general_preserves_mode_pins_and_channel() {
        let mut settings = Settings {
            mode: Mode::Replacement,
            beta_updates: true,
            show_welcome: false,
            intelligent_hide: false,
            ..Settings::default()
        };
        let pins = settings.pinned.clone();
        reset_general(&mut settings);
        assert!(settings.show_welcome && settings.intelligent_hide && settings.beta_updates);
        assert_eq!(settings.mode, Mode::Replacement);
        assert_eq!(settings.pinned, pins);
    }

    #[test]
    fn reset_appearance_only_touches_appearance() {
        let mut s = Settings {
            theme: Theme::Dark,
            icon_size: 70.0,
            dock_roundness: 100,
            icon_shape: IconShape::Circle,
            show_media: false,
            show_clock: false,
            monitor: 2,
            dock_x: 0.1,
            ..Settings::default()
        };
        reset_appearance(&mut s);
        let d = Settings::default();
        assert_eq!(s.theme, d.theme);
        assert_eq!(s.icon_size, d.icon_size);
        assert_eq!(s.dock_roundness, d.dock_roundness);
        assert_eq!(s.icon_shape, d.icon_shape);
        assert_eq!(s.show_media, d.show_media);
        assert_eq!(s.show_clock, d.show_clock);
        assert_eq!(
            (s.monitor, s.dock_x),
            (2, 0.1),
            "layout fields must survive"
        );
    }

    #[test]
    fn update_button_requires_click_and_download_progress_is_bounded() {
        let ctx = Context::default();
        let release = crate::update_state::Release {
            version: "9.0.0".into(),
            tag: "v9.0.0".into(),
            setup_name: "DesktopUI-Setup-9.0.0.exe".into(),
            setup_size: 100,
            digest: None,
            notes: "Example release notes".into(),
        };
        let status = UpdateStatus::Available(release.clone());
        let mut commands = Vec::new();
        let mut settings = Settings::default();
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(450., 510.));
        let draw = |ctx: &Context, commands: &mut Vec<Command>, _settings: &mut Settings| {
            CentralPanel::default()
                .frame(Frame::none())
                .show(ctx, |ui| {
                    update_status_ui(ui, Palette::new(false), &status, "", false, commands);
                });
        };
        let result = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| draw(ctx, &mut commands, &mut settings),
        );
        assert!(commands.is_empty());
        // Find the rendered label rather than assuming font-dependent coordinates.
        let mut target = None;
        for shape in result.shapes {
            if let Shape::Text(t) = shape.shape {
                if t.galley.text() == "Update Now…" {
                    target = Some(t.pos + t.galley.size() / 2.);
                }
            }
        }
        let pos = target.expect("visible update button");
        click(pos, |events| {
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ctx| draw(ctx, &mut commands, &mut settings),
            );
        });
        assert!(
            commands.iter().any(|c| matches!(c, Command::InstallUpdate)),
            "{commands:?}"
        );
        let downloading = UpdateStatus::Downloading {
            release,
            received: 200,
            total: 100,
        };
        assert!(downloading.busy());
        assert_eq!(downloading.progress(), Some(1.0));
    }

    #[test]
    fn built_in_settings_row_opens_internal_page() {
        let ctx = Context::default();
        let mut commands = Vec::new();
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(400., 80.));
        let mut frame = |events: Vec<Event>| {
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default()
                        .frame(Frame::none())
                        .show(ctx, |ui| {
                            built_in_settings_row(
                                ui,
                                Palette::new(false),
                                false,
                                IconShape::Native,
                                &mut commands,
                            );
                        });
                },
            );
        };
        frame(vec![]);
        click(pos2(80., 21.), &mut frame);
        assert_eq!(commands.len(), 1, "{commands:?}");
        assert!(matches!(commands[0], Command::Settings));
    }

    #[test]
    fn launcher_pin_and_unpin_buttons_do_not_open_the_app() {
        let target = Path::new("calculator.exe");
        for pinned in [false, true] {
            let ctx = Context::default();
            let mut commands = vec![];
            let screen = Rect::from_min_size(Pos2::ZERO, vec2(400., 80.));
            let icons = HashMap::new();
            let mut frame = |events: Vec<Event>| {
                let _ = ctx.run(
                    RawInput {
                        screen_rect: Some(screen),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        CentralPanel::default()
                            .frame(Frame::none())
                            .show(ctx, |ui| {
                                launcher_row(
                                    ui,
                                    Palette::new(false),
                                    &Entry {
                                        name: "Calculator",
                                        detail: "Application",
                                        target,
                                        args: "--test",
                                        kind: EntryKind::App { pinned },
                                    },
                                    &icons,
                                    IconShape::Native,
                                    &mut commands,
                                );
                            });
                    },
                );
            };
            frame(vec![]);
            click(pos2(359., 21.), &mut frame);
            assert!(!commands.iter().any(|c| matches!(c, Command::Launch { .. })));
            assert!(
                commands.iter().any(|c| match c {
                    Command::PinApp {
                        name,
                        target: path,
                        args,
                    } => !pinned && name == "Calculator" && path == target && args == "--test",
                    Command::UnpinApp(path) => pinned && path == target,
                    _ => false,
                }),
                "{commands:?}"
            );
        }
    }

    #[test]
    fn battery_states_are_distinct() {
        assert_eq!(
            battery_label(&PowerState::default()).1,
            "Waiting for Windows power data"
        );
        assert_eq!(
            battery_label(&PowerState {
                percent: Some(100),
                ac_online: true,
                ..Default::default()
            })
            .1,
            "Fully charged"
        );
        assert_eq!(
            battery_label(&PowerState {
                percent: Some(72),
                charging: true,
                ac_online: true,
                ..Default::default()
            })
            .1,
            "Charging"
        );
        assert_eq!(
            battery_label(&PowerState {
                battery_present: Some(false),
                ..Default::default()
            })
            .0,
            "AC power"
        );
    }

    #[test]
    fn battery_time_remaining_formats_hours_and_minutes() {
        let on_battery = PowerState {
            percent: Some(40),
            secs_remaining: Some(2 * 3600 + 5 * 60),
            ..Default::default()
        };
        assert_eq!(battery_label(&on_battery).1, "2h 05m remaining");
    }

    #[test]
    fn truncate_counts_characters_not_bytes() {
        assert_eq!(truncate("abc", 5), "abc");
        assert_eq!(truncate("abcdef", 3), "abc…");
        assert_eq!(truncate("héllo wörld", 5), "héllo…");
        assert_eq!(truncate("", 3), "");
    }

    #[test]
    fn fitted_text_never_exceeds_its_rect() {
        let ctx = Context::default();
        let rect = Rect::from_min_size(pos2(10., 10.), vec2(90., 20.));
        let output = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(200., 100.))),
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default()
                    .frame(Frame::none())
                    .show(ctx, |ui| {
                        fitted(ui.painter(), rect, &"W".repeat(300), 14., Color32::WHITE);
                    });
            },
        );
        let mut seen = false;
        for shape in output.shapes {
            if let Shape::Text(t) = shape.shape {
                seen = true;
                assert!(
                    t.galley.size().x <= rect.width() + 0.5,
                    "{:?}",
                    t.galley.size()
                );
                assert!(t.galley.text().ends_with('…'));
            }
        }
        assert!(seen, "no text painted");
    }

    #[test]
    fn rank_apps_orders_prefix_before_substring_and_filters() {
        let entry = |n: &str| LauncherEntry {
            name: n.into(),
            target: PathBuf::from(format!("{n}.exe")),
            args: String::new(),
        };
        let apps = vec![entry("Super Calc"), entry("Calculator"), entry("Notepad")];
        let names: Vec<_> = rank_apps(&apps, "calc")
            .iter()
            .map(|e| e.name.clone())
            .collect();
        assert_eq!(names, ["Calculator", "Super Calc"]);
    }

    fn enter_fixture() -> (LauncherEntry, FileSearchResult) {
        (
            LauncherEntry {
                name: "Calculator".into(),
                target: PathBuf::from("calc.exe"),
                args: "--x".into(),
            },
            FileSearchResult {
                query: "calc".into(),
                files: vec![FileEntry {
                    name: "calc.txt".into(),
                    path: PathBuf::from("C:/calc.txt"),
                    folder: false,
                }],
                ..Default::default()
            },
        )
    }

    #[test]
    fn enter_prefers_apps_then_files_and_never_launches_stale_results() {
        let (app, files) = enter_fixture();
        let launch_target = |c: Option<Command>| match c {
            Some(Command::Launch { target, .. }) => Some(target),
            _ => None,
        };
        // Apps first.
        let c = enter_command(true, true, "calc", false, &[&app], &files, true);
        assert_eq!(launch_target(c), Some(PathBuf::from("calc.exe")));
        // No app match -> first file.
        let c = enter_command(true, true, "calc", false, &[], &files, true);
        assert_eq!(launch_target(c), Some(PathBuf::from("C:/calc.txt")));
        // Files-only tab ignores apps.
        let c = enter_command(false, true, "calc", false, &[&app], &files, true);
        assert_eq!(launch_target(c), Some(PathBuf::from("C:/calc.txt")));
        // Results for an older query must not be launched.
        assert!(enter_command(false, true, "calc", false, &[], &files, false).is_none());
        // ...nor while a search is still running.
        let busy = FileSearchResult {
            busy: true,
            ..files.clone()
        };
        assert!(enter_command(false, true, "calc", false, &[], &busy, true).is_none());
    }

    #[test]
    fn enter_opens_builtin_settings_when_asked_for_by_name() {
        let (app, files) = enter_fixture();
        let c = enter_command(true, true, "Settings", true, &[&app], &files, true);
        assert!(matches!(c, Some(Command::Settings)));
        let c = enter_command(true, true, "desktopui settings", true, &[], &files, true);
        assert!(matches!(c, Some(Command::Settings)));
        // A partial settings match must not hijack a real app match.
        let c = enter_command(true, true, "set", true, &[&app], &files, true);
        assert!(matches!(c, Some(Command::Launch { .. })));
    }

    /// Regression: egui's single-line TextEdit drops focus on Enter, so the
    /// launcher must also look at `lost_focus()`.
    #[test]
    fn pressing_enter_in_the_search_box_launches_the_top_match() {
        let ctx = Context::default();
        let mut input = PanelInput {
            search: "calc".into(),
            autofocus: true,
            ..Default::default()
        };
        let (app, files) = enter_fixture();
        let apps = vec![app];
        let rect = Rect::from_min_size(pos2(10., 10.), vec2(LAUNCHER_WIDTH, LAUNCHER_HEIGHT));
        let mut commands = vec![];
        for frame in 0..4 {
            let events = if frame == 3 {
                vec![Event::Key {
                    key: Key::Enter,
                    physical_key: Some(Key::Enter),
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }]
            } else {
                vec![]
            };
            commands.clear();
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(rect.expand(10.)),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default()
                        .frame(Frame::none())
                        .show(ctx, |ui| {
                            launcher(
                                ui,
                                rect,
                                false,
                                &apps,
                                &files,
                                &[],
                                &Settings::default(),
                                &HashMap::new(),
                                &mut input,
                                false,
                                None,
                                &mut commands,
                            );
                        });
                },
            );
        }
        assert!(
            commands.iter().any(
                |c| matches!(c, Command::Launch { target, .. } if target == Path::new("calc.exe"))
            ),
            "{commands:?}"
        );
    }
}

#[cfg(test)]
mod panel_regressions {
    use super::*;

    fn wifi_fixture() -> WifiList {
        WifiList {
            networks: (0..100)
                .map(|n| WifiNetwork {
                    interface: 1,
                    ssid: format!("network-{n}").into_bytes(),
                    name: format!("Network {n} {}", "W".repeat(48)),
                    profile: None,
                    security: WifiSecurity::Wpa2Personal,
                    signal: 70,
                    connected: false,
                    connectable: true,
                })
                .collect(),
            busy: false,
            message: Some("A long Windows scan status. ".repeat(9)),
        }
    }

    fn bt_fixture() -> BluetoothList {
        BluetoothList {
            devices: (0..100)
                .map(|n| BluetoothEntry {
                    id: n.to_string(),
                    name: format!("Bluetooth device {n} {}", "W".repeat(48)),
                    paired: n < 30,
                    connected: false,
                    can_pair: n >= 30,
                })
                .collect(),
            busy: true,
            message: Some("Searching for nearby devices. ".repeat(8)),
        }
    }

    /// Every painted triangle, after clipping, must stay inside `panel`.
    pub(super) fn check_paint_bounds(ctx: &Context, output: FullOutput, panel: Rect) {
        for primitive in ctx.tessellate(output.shapes, output.pixels_per_point) {
            if let epaint::Primitive::Mesh(mesh) = primitive.primitive {
                for tri in mesh.indices.chunks_exact(3) {
                    let r = Rect::from_points(&[
                        mesh.vertices[tri[0] as usize].pos,
                        mesh.vertices[tri[1] as usize].pos,
                        mesh.vertices[tri[2] as usize].pos,
                    ])
                    .intersect(primitive.clip_rect);
                    if r.is_positive() {
                        assert!(
                            panel.expand(1.5).contains_rect(r),
                            "paint outside panel: {r:?} vs {panel:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn crowded_network_panels_clip_all_paint_and_offscreen_clicks() {
        let radio = RadioSnapshot {
            wifi: Some(true),
            bluetooth: Some(true),
            connected: vec![],
        };
        let wifi = wifi_fixture();
        let bt = bt_fixture();
        for light in [false, true] {
            for size in [vec2(418., 484.), vec2(300., 270.)] {
                for bluetooth in [false, true] {
                    let ctx = Context::default();
                    let mut input = PanelInput::default();
                    let mut commands = vec![];
                    let rect = Rect::from_min_size(pos2(10., 10.), size);
                    let outside = pos2(rect.right() - 60., rect.bottom() + 30.);
                    let button = |pressed| Event::PointerButton {
                        pos: outside,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    };
                    for events in [
                        vec![],
                        vec![Event::PointerMoved(outside), button(true)],
                        vec![button(false)],
                    ] {
                        let output = ctx.run(
                            RawInput {
                                screen_rect: Some(rect.expand(100.)),
                                events,
                                ..Default::default()
                            },
                            |ctx| {
                                CentralPanel::default()
                                    .frame(Frame::none())
                                    .show(ctx, |ui| {
                                        if bluetooth {
                                            bluetooth_panel(
                                                ui,
                                                rect,
                                                light,
                                                &radio,
                                                &bt,
                                                &mut input,
                                                &mut commands,
                                            );
                                        } else {
                                            wifi_panel(
                                                ui,
                                                rect,
                                                light,
                                                &radio,
                                                &wifi,
                                                &mut input,
                                                &mut commands,
                                            );
                                        }
                                    });
                            },
                        );
                        check_paint_bounds(&ctx, output, rect);
                        assert!(
                            commands.is_empty(),
                            "offscreen input triggered {commands:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn crowded_launcher_clips_file_results() {
        let ctx = Context::default();
        let mut input = PanelInput {
            search: "test".into(),
            search_kind: SearchKind::Files,
            ..Default::default()
        };
        let rect = Rect::from_min_size(pos2(10., 10.), vec2(310., 280.));
        let files = FileSearchResult {
            request: 1,
            query: "test".into(),
            files: (0..100)
                .map(|i| FileEntry {
                    name: format!("Test {i} {}", "W".repeat(60)),
                    path: PathBuf::from(format!("C:/Documents/Test {i}.txt")),
                    folder: i % 7 == 0,
                })
                .collect(),
            busy: false,
            limited: true,
        };
        let mut commands = vec![];
        let output = ctx.run(
            RawInput {
                screen_rect: Some(rect.expand(100.)),
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default()
                    .frame(Frame::none())
                    .show(ctx, |ui| {
                        launcher(
                            ui,
                            rect,
                            false,
                            &[],
                            &files,
                            &[],
                            &Settings::default(),
                            &HashMap::new(),
                            &mut input,
                            false,
                            None,
                            &mut commands,
                        );
                    });
            },
        );
        check_paint_bounds(&ctx, output, rect);
        assert!(commands.is_empty());
    }

    #[test]
    fn detail_pages_render_without_side_effects() {
        let power = PowerState::default();
        let audio = AudioState {
            level: 0.4,
            muted: true,
            device: "Speakers".into(),
            available: true,
        };
        let net = NetState::default();
        let radios = RadioSnapshot {
            wifi: Some(true),
            bluetooth: None,
            connected: vec![],
        };
        let outputs = vec![
            AudioOutput {
                name: "Speakers".into(),
                current: true,
            },
            AudioOutput {
                name: "Headphones".into(),
                current: false,
            },
        ];
        for page in [Page::Sound, Page::Accessibility, Page::Display] {
            let ctx = Context::default();
            let rect = Rect::from_min_size(pos2(10., 10.), vec2(WIDTH, DETAIL_HEIGHT));
            let mut commands = vec![];
            let output = ctx.run(
                RawInput {
                    screen_rect: Some(rect.expand(10.)),
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default()
                        .frame(Frame::none())
                        .show(ctx, |ui| {
                            extra_panel(
                                ui,
                                rect,
                                false,
                                page,
                                State {
                                    power: &power,
                                    audio: &audio,
                                    net: &net,
                                    radios: &radios,
                                    native_switches: Default::default(),
                                    brightness: None,
                                    health: None,
                                    notice: None,
                                    light: false,
                                },
                                &outputs,
                                &mut commands,
                            );
                        });
                },
            );
            check_paint_bounds(&ctx, output, rect);
            assert!(commands.is_empty(), "{page:?}: {commands:?}");
        }
    }
}

pub fn folder_stack(
    ui: &mut Ui,
    rect: Rect,
    light: bool,
    path: Option<&Path>,
    destination_title: Option<&str>,
    entries: &[crate::platform::dock_extras::Entry],
    error: Option<&str>,
    list: bool,
    fan: bool,
    columns: u8,
    show_icons: bool,
    icons: &HashMap<String, TextureHandle>,
    animation_interval: std::time::Duration,
    progress: f32,
    out: &mut Vec<Command>,
) {
    let (mut ui, p) = panel(ui, rect, light);
    let title = destination_title
        .map(str::to_owned)
        .or_else(|| {
            path.and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "Folder".into());
    let list = list || destination_title.is_some();
    let fan = fan && !list;
    header(&mut ui, p, &title, out);
    ui.horizontal_wrapped(|ui| {
        if let Some(path) = path {
            if let Some(parent) = path.parent() {
                if ui.button("Up").clicked() {
                    out.push(Command::OpenStack(parent.to_owned()));
                }
            }
            if ui.button("Open in Explorer").clicked() {
                out.push(Command::Launch {
                    target: path.to_owned(),
                    args: String::new(),
                });
            }
            if ui.button("Refresh").clicked() {
                out.push(Command::OpenStack(path.to_owned()));
            }
        }
    });
    let _ = scroll_body(&mut ui, rect.shrink(PANEL_PAD), 0., "stack-grid", |ui| {
        if let Some(error) = error {
            msg(ui, p, error);
        } else if entries.is_empty() {
            msg(
                ui,
                p,
                "No entries yet. This folder may be empty or loading.",
            );
        }
        if progress < 1.0 {
            ui.ctx().request_repaint_after(animation_interval);
        }
        let columns = f32::from(columns.clamp(2, 5));
        let grid_width = ((ui.available_width() - (columns - 1.0) * ui.spacing().item_spacing.x)
            / columns)
            .max(1.0);
        let draw_entries = |ui: &mut Ui| {
            for (index, entry) in entries.iter().enumerate() {
                let reveal = (progress * 1.35 - (index.min(12) as f32 * 0.025)).clamp(0.0, 1.0);
                ui.set_opacity(0.15 + 0.85 * reveal);
                let prefix = if entry.folder { "Folder" } else { "File" };
                let name: String = entry.name.chars().take(26).collect();
                let label = if list || fan {
                    format!("{prefix}  {name}")
                } else {
                    format!("{prefix}\n{name}")
                };
                // Shell's existing icon-only worker is shared with the dock. Never
                // extract more than 24 stack icons per opening; no content capture.
                let icon = if show_icons && destination_title.is_none() && index < 24 {
                    let key = key_of(&entry.path);
                    icons.get(&key).map(|texture| texture.id())
                } else {
                    None
                };
                let button = if let Some(id) = icon {
                    Button::image_and_text(Image::new((id, vec2(20.0, 20.0))), label)
                } else {
                    Button::new(label)
                };
                let clicked = if fan {
                    // Staggered stack cards create a fan while preserving
                    // non-overlapping, keyboard-reachable targets.
                    ui.horizontal(|ui| {
                        let indent = (index.min(6) as f32 * 5.0).min(ui.available_width() * 0.13);
                        ui.add_space(indent);
                        ui.add_enabled_ui(reveal >= 0.8, |ui| {
                            ui.add_sized([ui.available_width().max(1.0), 40.0], button)
                                .on_hover_text(&entry.name)
                                .clicked()
                        })
                        .inner
                    })
                    .inner
                } else {
                    let button_size = if list {
                        [ui.available_width().max(1.0), 34.0]
                    } else {
                        [grid_width.min(ui.available_width().max(1.0)), 60.0]
                    };
                    ui.add_enabled_ui(reveal >= 0.8, |ui| {
                        ui.add_sized(button_size, button)
                            .on_hover_text(&entry.name)
                            .clicked()
                    })
                    .inner
                };
                if clicked {
                    if entry.folder {
                        out.push(Command::OpenStack(entry.path.clone()));
                    } else {
                        out.push(Command::Launch {
                            target: entry.path.clone(),
                            args: String::new(),
                        });
                    }
                }
                ui.set_opacity(1.0);
            }
        };
        if list || fan {
            ui.vertical(draw_entries);
        } else {
            ui.horizontal_wrapped(draw_entries);
        }
    });
}
// A compact empty panel and larger scroll viewport only when there is activity.
pub(crate) fn notification_height(
    rows: usize,
    history: usize,
    update: bool,
    warning: bool,
    quiet: bool,
) -> f32 {
    let content = if rows == 0 && history == 0 && !update && !warning {
        152.0
    } else {
        rows.min(5) as f32 * 82.0
            + history.min(5) as f32 * 40.0
            + if update { 155.0 } else { 0.0 }
            + if warning { 145.0 } else { 0.0 }
            + if history > 0 { 28.0 } else { 0.0 }
    };
    (content + 118.0 + if quiet { 28.0 } else { 0.0 }).clamp(270.0, DETAIL_HEIGHT)
}

pub(crate) fn notification_bell(painter: &Painter, center: Pos2, color: Color32, scale: f32) {
    let point = |x: f32, y: f32| center + vec2(x, y) * scale;
    let stroke = Stroke::new(1.7 * scale, color);
    painter.add(Shape::line(
        vec![
            point(-9.0, 5.0),
            point(-7.0, 2.0),
            point(-7.0, -3.0),
            point(-6.0, -7.0),
            point(-3.0, -10.0),
            point(3.0, -10.0),
            point(6.0, -7.0),
            point(7.0, -3.0),
            point(7.0, 2.0),
            point(9.0, 5.0),
            point(-9.0, 5.0),
        ],
        stroke,
    ));
    painter.circle_filled(point(0.0, 9.0), 1.7 * scale, color);
}

fn notification_age(at: std::time::Instant) -> String {
    let seconds = at.elapsed().as_secs();
    match seconds {
        0..=59 => "Just now".into(),
        60..=3599 => format!("{}m ago", seconds / 60),
        3600..=86399 => format!("{}h ago", seconds / 3600),
        _ => format!("{}d ago", seconds / 86400),
    }
}

fn notification_card(ui: &mut Ui, p: Palette, highlighted: bool, body: impl FnOnce(&mut Ui)) {
    Frame::none()
        .fill(p.tile)
        .stroke(Stroke::new(
            1.0_f32,
            if highlighted {
                p.accent.gamma_multiply(0.65)
            } else {
                p.border
            },
        ))
        .rounding(13.0)
        .inner_margin(12.0)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            body(ui);
        });
}

pub(crate) fn update_notification_visible(update: Option<&UpdateStatus>) -> bool {
    matches!(
        update,
        Some(
            UpdateStatus::Available(_)
                | UpdateStatus::Downloading { .. }
                | UpdateStatus::Cancelling
                | UpdateStatus::InstallerOpen
                | UpdateStatus::Failed(_)
        )
    )
}

// Group by stable dock application identity, not the display name (two
// different programs can have the same name). The bounded history remains local.
pub(crate) type NotificationActivity = (String, String, String, std::time::Instant);

fn notification_groups(
    history: &[NotificationActivity],
) -> Vec<(&str, &str, Vec<(&str, std::time::Instant)>)> {
    let mut groups: Vec<(&str, &str, Vec<(&str, std::time::Instant)>)> = Vec::new();
    for (key, name, detail, at) in history {
        if let Some(index) = groups.iter().position(|group| group.0 == key.as_str()) {
            groups[index].2.push((detail.as_str(), *at));
        } else {
            groups.push((key.as_str(), name.as_str(), vec![(detail.as_str(), *at)]));
        }
    }
    groups
}

pub(crate) fn notification_group_count(history: &[NotificationActivity]) -> usize {
    history
        .iter()
        .map(|event| event.0.as_str())
        .collect::<std::collections::HashSet<_>>()
        .len()
}

fn grouped_activity(ui: &mut Ui, p: Palette, events: &[(&str, std::time::Instant)]) {
    if events.is_empty() {
        return;
    }
    CollapsingHeader::new(format!(
        "{} recent event{}",
        events.len(),
        if events.len() == 1 { "" } else { "s" }
    ))
    .id_salt("group-activity")
    .show(ui, |ui| {
        for (detail, at) in events {
            msg(ui, p, &format!("{detail} · {}", notification_age(*at)));
        }
    });
}

pub fn notification_panel(
    ui: &mut Ui,
    rect: Rect,
    light: bool,
    rows: &[(String, String, crate::platform::notifications::Badge)],
    icons: &HashMap<String, TextureHandle>,
    history: &[NotificationActivity],
    quiet: bool,
    animate: bool,
    update: Option<&UpdateStatus>,
    out: &mut Vec<Command>,
) {
    let (mut ui, p) = panel(ui, rect, light);
    ui.spacing_mut().item_spacing = vec2(8.0, 9.0);
    ui.horizontal(|ui| {
        let (icon, _) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::hover());
        ui.painter()
            .rect_filled(icon, 10.0, p.accent.gamma_multiply(0.15));
        notification_bell(ui.painter(), icon.center(), p.accent, 0.9);
        ui.vertical(|ui| {
            panel_title(ui, p, "Notifications", 20.0);
            if !rows.is_empty() {
                ui.label(
                    RichText::new(format!(
                        "{} app{}",
                        rows.len(),
                        if rows.len() == 1 { "" } else { "s" }
                    ))
                    .size(11.0)
                    .color(p.muted),
                );
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .add_sized([28.0, 28.0], Button::new("×"))
                .on_hover_text("Close notifications")
                .clicked()
            {
                out.push(Command::DismissPanel);
            }
            if ui
                .add_sized([28.0, 28.0], Button::new("‹"))
                .on_hover_text("Back to Control Center")
                .clicked()
            {
                out.push(Command::Quick);
            }
        });
    });
    if quiet {
        ui.label(
            RichText::new("Quiet mode · dock alerts paused")
                .size(12.0)
                .color(p.muted),
        );
    }
    ui.add_space(4.0);
    let warning = conflict_warning();
    let has_update = update_notification_visible(update);
    let now = ui.ctx().input(|i| i.time);
    let arrivals = ui.ctx().data_mut(|d| {
        let id = Id::new("notification-card-arrivals");
        let mut seen = d.get_temp::<HashMap<String, f64>>(id).unwrap_or_default();
        seen.retain(|key, _| rows.iter().any(|row| &row.0 == key));
        for (key, _, _) in rows {
            seen.entry(key.clone()).or_insert(now);
        }
        d.insert_temp(id, seen.clone());
        seen
    });
    let groups = notification_groups(history);
    let mut footer = scroll_body(
        &mut ui,
        rect.shrink(PANEL_PAD),
        43.0,
        "notification-list",
        |ui| {
            if has_update {
                notification_card(ui, p, true, |ui| {
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::hover());
                        ui.painter()
                            .rect_filled(r, 9.0, p.accent.gamma_multiply(0.16));
                        if !paint_themed_settings_icon(ui.painter(), r.shrink(4.0), p, false) {
                            glyph(ui.painter(), r.center(), Icon::Refresh, p.accent);
                        }
                        ui.label(RichText::new("DesktopUI").strong().color(p.text));
                    });
                    match update {
                        Some(UpdateStatus::Available(release)) => {
                            ui.label(
                                RichText::new("Software update available")
                                    .size(16.0)
                                    .strong(),
                            );
                            msg(
                                ui,
                                p,
                                &format!("Version {} is ready to install.", release.version),
                            );
                            if ui
                                .add_sized(
                                    [ui.available_width(), 32.0],
                                    Button::new(
                                        RichText::new("Update now").strong().color(p.on_accent),
                                    )
                                    .fill(p.accent),
                                )
                                .clicked()
                            {
                                out.push(Command::InstallUpdate);
                            }
                        }
                        Some(UpdateStatus::Downloading {
                            received, total, ..
                        }) => {
                            ui.label(RichText::new("Downloading update").strong());
                            ui.add(
                                ProgressBar::new(
                                    (*received as f64 / (*total).max(1) as f64).clamp(0.0, 1.0)
                                        as f32,
                                )
                                .show_percentage(),
                            );
                            if ui.button("Cancel download").clicked() {
                                out.push(Command::CancelUpdate);
                            }
                        }
                        Some(UpdateStatus::Cancelling) => msg(ui, p, "Cancelling download…"),
                        Some(UpdateStatus::InstallerOpen) => {
                            msg(ui, p, "Installer open. Follow the setup instructions.")
                        }
                        Some(UpdateStatus::Failed(message)) => {
                            ui.label(RichText::new("Update failed").strong().color(p.danger));
                            msg(ui, p, message);
                            show_error_suggestion(ui, p, message);
                            if ui.button("Check again").clicked() {
                                out.push(Command::CheckUpdates);
                            }
                        }
                        _ => {}
                    }
                });
            }
            if let Some(warning) = &warning {
                notification_card(ui, p, false, |ui| {
                    ui.label(
                        RichText::new("Taskbar compatibility")
                            .strong()
                            .color(p.danger),
                    );
                    msg(ui, p, warning);
                    if ui.button("Open Settings").clicked() {
                        out.push(Command::Settings);
                    }
                });
            }
            if rows.is_empty() && history.is_empty() && !has_update && warning.is_none() {
                ui.vertical_centered(|ui| {
                    ui.add_space(18.0);
                    let (r, _) = ui.allocate_exact_size(vec2(56.0, 56.0), Sense::hover());
                    ui.painter()
                        .circle_filled(r.center(), 28.0, p.accent.gamma_multiply(0.13));
                    notification_bell(ui.painter(), r.center(), p.accent, 1.5);
                    ui.add_space(5.0);
                    ui.label(
                        RichText::new(if quiet {
                            "Alerts are paused"
                        } else {
                            "You're all caught up"
                        })
                        .size(17.0)
                        .strong()
                        .color(p.text),
                    );
                    msg(ui, p, "No new dock notifications.");
                });
            }
            if !rows.is_empty() {
                section(ui, p, "App activity");
            }
            for (key, name, badge) in rows {
                ui.push_id(key, |ui| {
                    if animate {
                        let elapsed = (now - arrivals.get(key).copied().unwrap_or(now)) / 0.15;
                        let progress = elapsed.clamp(0.0, 1.0) as f32;
                        ui.set_opacity(0.45 + 0.55 * progress);
                        if progress < 1.0 {
                            ui.ctx().request_repaint();
                        }
                    }
                    notification_card(ui, p, false, |ui| {
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::hover());
                            if let Some(texture) = icons.get(key) {
                                ui.painter().image(
                                    texture.id(),
                                    r.shrink(2.0),
                                    Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                            } else {
                                ui.painter()
                                    .rect_filled(r, 10.0, p.accent.gamma_multiply(0.14));
                                notification_bell(ui.painter(), r.center(), p.accent, 0.9);
                            }
                            let label_width = (ui.available_width() - 36.0).max(24.0);
                            ui.allocate_ui_with_layout(
                                vec2(label_width, 0.0),
                                Layout::top_down(Align::Min),
                                |ui| {
                                    let (label_rect, _) = ui.allocate_exact_size(
                                        vec2(label_width, 18.0),
                                        Sense::hover(),
                                    );
                                    fitted(ui.painter(), label_rect, name, 14.0, p.text);
                                    let detail = if badge.count > 0 {
                                        format!(
                                            "{} notification{}",
                                            badge.count,
                                            if badge.count == 1 { "" } else { "s" }
                                        )
                                    } else {
                                        "Requests attention".into()
                                    };
                                    msg(ui, p, &detail);
                                    if let Some(at) = badge.pulse {
                                        msg(ui, p, &notification_age(at));
                                    }
                                },
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .add_sized([26.0, 27.0], Button::new("×"))
                                    .on_hover_text("Dismiss dock badge")
                                    .clicked()
                                {
                                    out.push(Command::ClearBadge(key.clone()));
                                }
                            });
                        });
                        if ui.button("Open app").clicked() {
                            out.push(Command::ActivateBadge(key.clone()));
                        }
                        if let Some((_, _, events)) =
                            groups.iter().find(|group| group.0 == key.as_str())
                        {
                            grouped_activity(ui, p, events);
                        }
                    });
                });
            }
            let archived: Vec<_> = groups
                .iter()
                .filter(|group| !rows.iter().any(|row| row.0.as_str() == group.0))
                .collect();
            if !archived.is_empty() {
                section(ui, p, "Recent activity");
                for (key, name, events) in archived {
                    ui.push_id(key, |ui| {
                        notification_card(ui, p, false, |ui| {
                            ui.label(RichText::new(*name).strong().color(p.text));
                            if let Some((detail, at)) = events.first() {
                                msg(ui, p, &format!("{detail} · {}", notification_age(*at)));
                            }
                            grouped_activity(ui, p, events);
                        });
                    });
                }
            }
        },
    );
    footer.add_space(5.0);
    footer.horizontal(|ui| {
        if ui.button("Clear all").on_hover_text("Clear local app badges and activity. This does not dismiss Windows notifications or software updates.").clicked() {
            out.push(Command::ClearAllBadges);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button("Windows notifications").on_hover_text("Open the Windows notification center").clicked() {
                out.push(Command::Shortcut(&[0x5b, 0x4e]));
            }
        });
    });
}

#[cfg(test)]
#[test]
fn notification_height_is_compact_and_bounded() {
    assert_eq!(notification_height(0, 0, false, false, false), 270.0);
    assert!(notification_height(1, 0, true, false, false) > 270.0);
    assert_eq!(
        notification_height(100, 100, true, true, true),
        DETAIL_HEIGHT
    );
}

#[cfg(test)]
#[test]
fn settings_search_finds_subpages() {
    assert!(settings_search_route(SettingsTab::System, "notifications"));
    assert!(settings_search_route(
        SettingsTab::Appearance,
        "low-resource"
    ));
    assert!(settings_search_route(SettingsTab::Updates, "channel"));
    assert!(!settings_search_route(SettingsTab::Updates, "calculator"));
    let ctx = Context::default();
    route_settings_search(&ctx, SettingsTab::Appearance, "auto-hide");
    assert_eq!(
        ctx.data_mut(|d| d.get_temp::<DesktopPage>(Id::new(SettingsTab::Appearance.id()))),
        Some(DesktopPage::Display)
    );
}

#[cfg(test)]
#[test]
fn every_catalog_label_routes_to_its_page() {
    let ctx = Context::default();
    for entry in catalog::GENERAL {
        route_settings_search(&ctx, SettingsTab::System, entry.label);
        assert_eq!(
            ctx.data_mut(|d| d.get_temp::<GeneralPage>(Id::new(SettingsTab::System.id()))),
            Some(entry.page)
        );
    }
    for entry in catalog::DESKTOP {
        route_settings_search(&ctx, SettingsTab::Appearance, entry.label);
        assert_eq!(
            ctx.data_mut(|d| d.get_temp::<DesktopPage>(Id::new(SettingsTab::Appearance.id()))),
            Some(entry.page)
        );
    }
    for (tab, entries) in [
        (SettingsTab::Updates, catalog::UPDATES),
        (SettingsTab::About, catalog::ABOUT),
    ] {
        for entry in entries {
            route_settings_search(&ctx, tab, entry.label);
            assert_eq!(
                ctx.data_mut(|d| d.get_temp::<InfoPage>(Id::new(tab.id()))),
                Some(entry.page)
            );
        }
    }
}

#[cfg(test)]
#[test]
fn notifications_render_without_dispatching_actions() {
    use crate::platform::notifications::Badge;
    let release = crate::update_state::Release {
        version: "9.0.0".into(),
        tag: "v9.0.0".into(),
        setup_name: "DesktopUI-Setup-9.0.0.exe".into(),
        setup_size: 100,
        digest: None,
        notes: String::new(),
    };
    let now = std::time::Instant::now();
    let rows = vec![(
        "demo".into(),
        "Example app".into(),
        Badge {
            count: 3,
            attention: false,
            pulse: Some(now),
        },
    )];
    let history = vec![(
        "demo".into(),
        "Example app".into(),
        "3 notifications".into(),
        now,
    )];
    for light in [true, false] {
        for status in [
            UpdateStatus::Idle,
            UpdateStatus::Available(release.clone()),
            UpdateStatus::Downloading {
                release: release.clone(),
                received: 50,
                total: 100,
            },
        ] {
            let ctx = Context::default();
            let rect = Rect::from_min_size(pos2(10.0, 10.0), vec2(WIDTH, DETAIL_HEIGHT));
            let mut actions = Vec::new();
            let result = ctx.run(
                RawInput {
                    screen_rect: Some(rect.expand(10.0)),
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default()
                        .frame(Frame::none())
                        .show(ctx, |ui| {
                            notification_panel(
                                ui,
                                rect,
                                light,
                                &rows,
                                &HashMap::new(),
                                &history,
                                false,
                                false,
                                Some(&status),
                                &mut actions,
                            );
                        });
                },
            );
            assert!(actions.is_empty());
            assert!(!result.shapes.is_empty());
        }
    }
}

/// Text stays readable on the glass whatever is behind it, in both themes.
#[cfg(test)]
#[test]
fn glass_text_is_readable_over_any_window() {
    fn luminance(rgb: [f32; 3]) -> f32 {
        let linear = rgb.map(|v| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2]
    }
    // egui colours are premultiplied, so this is how they land on the screen.
    let over = |c: Color32, under: [f32; 3]| {
        let [r, g, b, a] = c.to_array().map(|v| f32::from(v) / 255.0);
        [r, g, b]
            .into_iter()
            .zip(under)
            .map(|(top, below)| top + below * (1.0 - a))
            .collect::<Vec<_>>()
            .try_into()
            .unwrap()
    };
    let contrast = |c: Color32, under: [f32; 3]| {
        let (a, b) = (luminance(over(c, under)), luminance(under));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    };
    for light in [false, true] {
        let mut p = quick_palette(light);
        p.panel = glass_fill(&Settings::default(), light);
        assert!(p.is_glass());
        let off = p.settings_visuals(light).gray_out(p.text);
        // The small panels start from egui's own colours instead.
        let mut panel_visuals = if light {
            Visuals::light()
        } else {
            Visuals::dark()
        };
        p.apply_visuals(&mut panel_visuals);
        assert_eq!(panel_visuals.gray_out(p.text), off);
        for step in 0..=20 {
            let window = step as f32 / 20.0;
            let blurred = crate::dock_features::glass_backdrop(window, light);
            // The blur is slightly transparent and lets a little through unchanged.
            let behind = QUICK_BLUR * blurred + (1.0 - QUICK_BLUR) * window;
            let panel = over(p.panel, [behind; 3]);
            for (what, ground) in [
                ("panel", panel),
                ("card", over(p.tile, panel)),
                ("active card", over(quick_active(p), panel)),
            ] {
                for (name, color, least) in [
                    ("text", p.text, 4.0),
                    ("muted", p.muted, 3.2),
                    ("danger", p.danger, 2.6),
                    ("turned off", off, 1.6),
                ] {
                    let c = contrast(color, ground);
                    assert!(
                        c >= least,
                        "light {light}, window {window}: {name} on {what} is {c:.2}"
                    );
                }
            }
        }
    }
}

#[cfg(test)]
#[test]
fn grouped_notification_activity_preserves_distinct_app_ids() {
    let now = std::time::Instant::now();
    let history = vec![
        ("a".into(), "Same name".into(), "new".into(), now),
        ("b".into(), "Same name".into(), "other".into(), now),
        ("a".into(), "Same name".into(), "older".into(), now),
    ];
    let groups = notification_groups(&history);
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].2.len(), 2);
    assert_eq!(groups[0].2[0].0, "new");
    assert_eq!(groups[1].0, "b");
}

#[cfg(test)]
#[test]
fn suggestions_keep_update_integrity_and_recovery_safe() {
    assert!(error_suggestion("Installer checksum mismatch")
        .unwrap()
        .contains("Do not run"));
    assert!(error_suggestion("Update check failed: HTTP 404")
        .unwrap()
        .contains("channel"));
    assert!(error_suggestion("Failed to restore taskbar")
        .unwrap()
        .contains("Floating"));
    assert!(error_suggestion("Settings saved").is_none());
}

#[cfg(test)]
#[test]
fn live_appearance_preview_renders_narrow_and_wide_without_changing_preferences() {
    for edge in DockEdge::ALL {
        for light in [true, false] {
            let settings = Settings {
                dock_edge: edge,
                icon_size: 80.0,
                magnification: 1.8,
                ..Settings::default()
            };
            for width in [220.0, 450.0] {
                let ctx = Context::default();
                let result = ctx.run(
                    RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 340.0))),
                        ..Default::default()
                    },
                    |ctx| {
                        CentralPanel::default().show(ctx, |ui| {
                            dock_appearance_preview(ui, Palette::new(light), &settings)
                        });
                    },
                );
                assert!(!result.shapes.is_empty());
            }
        }
    }
}

#[cfg(test)]
#[test]
fn diagnostic_categories_do_not_include_raw_paths_or_secrets() {
    let category =
        diagnostic_category(r"Update failed: C:\Users\Example\secret.txt?token=private").unwrap();
    assert_eq!(category, "Update or installation issue");
    assert!(!category.contains("Example"));
    assert_eq!(diagnostic_category("Successfully saved"), None);
}

#[cfg(test)]
#[test]
fn launcher_queries_only_index_files_when_explicitly_selected() {
    assert!(!SearchKind::All.indexes_files("documents"));
    assert!(!SearchKind::Apps.indexes_files("documents"));
    assert!(!SearchKind::Files.indexes_files("a"));
    assert!(SearchKind::Files.indexes_files("ab"));
}
