//! The dock UI: model reconciliation, macOS-inspired magnification, springs, bounce, drag-reorder, Quick Settings.
use crate::{
    bus::{Bus, Event},
    controls::{self, Command as Control, Page, PanelInput},
    platform::{
        self, appearance,
        audio::AudioCmd,
        bluetooth,
        brightness::BrightnessCmd,
        launcher, menu, preview,
        radios::{RadioCmd, RadioSnapshot},
        shell, wifi,
    },
    settings::{DockEdge, DockStyle, Mode, PinnedApp, Settings, Theme},
    types::*,
    update_state::{Status as UpdateStatus, REPO},
};
#[path = "../Updates/dock_updates.rs"]
mod dock_updates;
#[path = "ui/secondary_docks.rs"]
mod secondary_docks;

use eframe::egui::{epaint::PathShape, *};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    ffi::c_void,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc,
    },
    time::{Duration, Instant, SystemTime},
};
use tokio::sync::broadcast::{self, error::TryRecvError};
use windows::Win32::Foundation::{HWND, RECT};

const PAD: f32 = 10.0;
const START_LOGO_BYTES: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/desktopui-startmenu.ico"));

// Decode once during startup. Keep the artwork's original colors and transparency.
fn decode_start_logo(bytes: &[u8]) -> Option<::image::RgbaImage> {
    if bytes.is_empty() {
        return None;
    }
    match ::image::load_from_memory_with_format(bytes, ::image::ImageFormat::Ico) {
        Ok(image) => {
            let mut rgba = image.into_rgba8();
            crate::icon_art::premultiply(&mut rgba);
            Some(rgba)
        }
        Err(error) => {
            tracing::warn!("Invalid embedded ICO: {error}; using built-in logo");
            None
        }
    }
}

/// The Start artwork is set in `config/artwork.ini`. Without a valid file, use
/// the logo from the installed copy of Windows.
fn load_start_art() -> Option<::image::RgbaImage> {
    decode_start_logo(START_LOGO_BYTES)
        .or_else(platform::icons::windows_logo)
        .map(crate::icon_art::trim)
}

fn start_texture(ctx: &Context, art: &::image::RgbaImage) -> TextureHandle {
    ctx.load_texture(
        "desktopui-startmenu",
        controls::fitted_icon(art),
        controls::ICON_TEXTURE,
    )
}

#[cfg(test)]
mod start_logo_tests {
    use super::*;

    #[test]
    fn missing_or_invalid_icon_uses_fallback() {
        assert!(decode_start_logo(&[]).is_none());
        assert!(decode_start_logo(b"not an icon").is_none());
    }

    #[test]
    fn valid_ico_preserves_alpha_and_dimensions() {
        let icon = ::image::RgbaImage::from_pixel(16, 16, ::image::Rgba([30, 120, 200, 128]));
        let mut data = std::io::Cursor::new(Vec::new());
        ::image::DynamicImage::ImageRgba8(icon)
            .write_to(&mut data, ::image::ImageFormat::Ico)
            .unwrap();
        let decoded = decode_start_logo(data.get_ref()).unwrap();
        assert_eq!(decoded.dimensions(), (16, 16));
        // Premultiplied: 30, 120 and 200 at half opacity.
        assert_eq!(decoded.get_pixel(0, 0).0, [15, 60, 100, 128]);
    }
}

// ---------- springs ----------
#[derive(Clone, Copy, Default)]
struct Spring {
    v: f32,
    vel: f32,
}
impl Spring {
    fn at(v: f32) -> Self {
        Self { v, vel: 0.0 }
    }
    /// Returns true while still moving. `zeta` < 1 gives the elastic overshoot.
    fn step(&mut self, target: f32, dt: f32, k: f32, zeta: f32) -> bool {
        if (self.v - target).abs() <= 0.0015 && self.vel.abs() <= 0.02 {
            *self = Self::at(target);
            return false;
        }
        let c = 2.0 * zeta * k.sqrt();
        let n = ((dt / 0.004).ceil() as i32).max(1);
        let h = dt / n as f32;
        for _ in 0..n {
            let a = k * (target - self.v) - c * self.vel;
            self.vel += a * h;
            self.v += self.vel * h;
        }
        let moving = (self.v - target).abs() > 0.0015 || self.vel.abs() > 0.02;
        if !moving {
            *self = Self::at(target);
        }
        moving
    }
}

// ---------- model ----------
#[derive(Clone, Copy, PartialEq, Eq)]
enum ItemKind {
    App,
    Recent,
    Folder,
    Recycle,
    Minimized,
    TaskView,
}
struct ItemData {
    kind: ItemKind,
    key: String,
    name: String,
    path: PathBuf,
    args: String,
    pinned: bool,
    windows: Vec<AppWindow>,
}

struct AnimItem {
    kind: ItemKind,
    key: String,
    name: String,
    path: PathBuf,
    args: String,
    pinned: bool,
    windows: Vec<AppWindow>,
    presence: Spring,
    alive: bool,
    artwork_key: String,
    custom_artwork_key: Option<String>,
    custom_magnification: Option<f32>,
    separator_before: bool,
}
impl AnimItem {
    fn new(key: &str) -> Self {
        Self {
            kind: ItemKind::App,
            key: key.into(),
            name: String::new(),
            path: PathBuf::new(),
            args: String::new(),
            pinned: false,
            windows: vec![],
            presence: Spring::at(0.0),
            alive: true,
            artwork_key: String::new(),
            custom_artwork_key: None,
            custom_magnification: None,
            separator_before: false,
        }
    }
    fn cache_appearance(&mut self, settings: &Settings) {
        self.artwork_key = key_of(&self.path);
        self.custom_artwork_key = settings.custom_icon(&self.path).map(key_of);
        let rule = settings.app_rule(&self.path);
        self.custom_magnification = rule.and_then(|r| r.magnification);
        self.separator_before = rule.is_some_and(|r| r.separator_before);
    }

    fn apply(&mut self, d: ItemData) {
        self.kind = d.kind;
        self.name = d.name;
        self.path = d.path;
        self.args = d.args;
        self.pinned = d.pinned;
        self.windows = d.windows;
    }
}

struct ItemLayout {
    rect: Rect,
}
struct DockLayout {
    screen: Rect,
    panel: Rect,
    items: Vec<ItemLayout>,
    status: Rect,
    divider_x: f32,
    start: Rect,
    settings_app: Rect,
    widgets: Rect,
    media: Rect,
}

impl DockLayout {
    /// Magnified or bouncing icons that reach past the panel. The native window
    /// region must include them, or Windows cuts them off at the panel edge.
    fn icon_overhangs(&self) -> impl Iterator<Item = Rect> + '_ {
        // Room for antialiasing and the highlight behind an open panel's icon.
        const MARGIN: f32 = 2.0;
        let panel = self.panel.expand(1.0);
        [self.start, self.widgets, self.settings_app]
            .into_iter()
            .chain(self.items.iter().map(|item| item.rect))
            .filter(|rect| rect.is_positive())
            .map(|rect| rect.expand(MARGIN))
            .filter(move |rect| !panel.contains_rect(*rect))
    }
}

enum Action {
    Click(usize),
    DoubleClick(usize),
    MiddleClick(usize),
    ContextItem(usize),
    ContextDock,
    ToggleQuick,
    Notifications,
    Widgets,
    Media(platform::media::Command),
    OpenMediaSource(String),
    PictureInPicture,
    MoveMediaToTopbar,
    Drag(usize, Pos2),
    DragEnd(usize, Pos2),
    MoveDock(Pos2, bool, bool),
    ResizeDock(bool, bool),
    Control(Control),
    Start,
    Launcher,
    SettingsApp,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum MediaOpenOrigin {
    Dock,
    Topbar,
}

#[derive(Clone, Copy)]
enum WindowAction {
    RestoreAll,
    MinimizeAll,
    Remember,
    RestorePlacement,
    MoveNextDisplay,
    TileLeft,
    TileRight,
    Startup(bool),
}
#[derive(Clone)]
enum ItemMenu {
    None,
    Activate(isize),
    Launch,
    LaunchElevated,
    TogglePin,
    ShowInFolder,
    Properties,
    CloseAll,
    MinimizeApp,
    MinimizeOthers,
    WindowAction(WindowAction),
    TemporaryPin,
    ToggleSeparator,
    MuteNotifications,
    RecentDestinations,
}
#[derive(Clone)]
enum DockMenu {
    None,
    Settings,
    ToggleMode,
    ToggleAutostart,
    MoveTo(usize),
    Update,
    Quit,
    WindowsTaskbar,
    UndoUnpin,
    Shortcut(&'static [u16]),
}

/// Ephemeral approval for continuous controls. A decline suppresses repeated
/// slider events briefly, but never persists a grant or denial to settings.
#[derive(Clone, Copy, Default)]
struct SessionConsent {
    allowed: bool,
    retry_after: Option<Instant>,
}

impl SessionConsent {
    fn can_prompt(self, now: Instant) -> bool {
        !self.allowed && self.retry_after.is_none_or(|until| now >= until)
    }

    fn record(&mut self, allowed: bool, now: Instant) {
        self.allowed = allowed;
        self.retry_after = (!allowed).then_some(now + Duration::from_secs(2));
    }
}

/// Only newly enabled or materially changed desktop integrations require
/// consent here. Disabling them, especially for recovery, must remain easy.
fn desktop_change_needs_confirmation(old: &Settings, next: &Settings) -> bool {
    (old.mode == Mode::Replacement
        && next.mode == Mode::Replacement
        && next.hide_native_taskbar
        && !old.hide_native_taskbar)
        || (next.avoid_window_overlap && !old.avoid_window_overlap)
        || (next.top_bar_enabled
            && (!old.top_bar_enabled
                || (old.top_bar_desktop_only && !next.top_bar_desktop_only)
                || (next.top_bar_native_beta && !old.top_bar_native_beta)
                || (next.top_bar_all_displays && !old.top_bar_all_displays)))
        || (next.shortcuts.enabled && next.shortcuts != old.shortcuts)
        || (next.startup_app_actions && !old.startup_app_actions)
        || (next.window_placement_actions && !old.window_placement_actions)
        || (next.stack_drop_copy && !old.stack_drop_copy)
        || (next.file_drop_focus && !old.file_drop_focus)
        || (next.show_notification_badges && !old.show_notification_badges)
        || (next.app_rules.iter().any(|rule| {
            rule.restore_window_on_open
                && !old
                    .app_rule(&rule.app)
                    .is_some_and(|previous| previous.restore_window_on_open)
        }))
}

pub struct DockApp {
    hwnd: HWND,
    rx: broadcast::Receiver<Event>,
    settings: Settings,
    writer: crate::settings_writer::Writer,
    activity: crate::performance::Activity,
    activity_foreground: isize,
    integration_pause: Option<Settings>,
    pin_repair_rx: Option<mpsc::Receiver<Vec<(PinnedApp, PinnedApp)>>>,
    pin_import_rx: Option<mpsc::Receiver<anyhow::Result<platform::taskbar_pins::Found>>>,
    pin_import_status: Option<String>,
    environment: platform::process_metrics::Environment,
    environment_at: Instant,
    presentation: bool,
    preference_history: VecDeque<(Settings, Vec<String>)>,
    desktop_preview: Option<(Settings, Instant)>,
    reverting_preview: bool,
    launcher_deadline: Option<Instant>,
    safe_mode: bool,
    audio_consent: SessionConsent,
    brightness_consent: SessionConsent,
    icon_tx: mpsc::SyncSender<PathBuf>,
    site_icon_tx: mpsc::SyncSender<&'static str>,
    audio_tx: mpsc::SyncSender<AudioCmd>,
    radio_tx: mpsc::SyncSender<RadioCmd>,
    native_switch_tx: mpsc::SyncSender<platform::native_quick::Switch>,
    native_switch_rx: mpsc::Receiver<platform::native_quick::Reply>,
    native_switches: platform::native_quick::Switches,
    quick_acrylic: appearance::AcrylicBackdrop,
    /// A panel was opened but its window is not ready to show it yet.
    quick_waiting: bool,
    dock_acrylic: appearance::AcrylicBackdrop,
    settings_glass: appearance::WindowGlass,
    welcome_glass: appearance::WindowGlass,
    whats_new_glass: appearance::WindowGlass,
    window_motion: appearance::WindowMotion,
    /// Handles reported as minimizing since the last frame.
    newly_minimized: Vec<isize>,
    /// Shown for real once its picture has glided out of the dock.
    restoring: Option<AppWindow>,
    /// The last foreground window and where it was.
    last_front: Option<(isize, windows::Win32::Foundation::RECT)>,
    resize_drag: Option<(i32, i32, f32, f32)>,
    fullscreen_active: bool,
    brightness_tx: mpsc::SyncSender<BrightnessCmd>,
    snapshot: Arc<Snapshot>,
    snapshot_received: bool,
    notification_tx: mpsc::Sender<platform::notifications::Command>,
    notification_rx: mpsc::Receiver<platform::notifications::Update>,
    notification_tracker: platform::notifications::Tracker,
    order: Vec<String>,
    items: Vec<AnimItem>,
    icons: HashMap<String, TextureHandle>,
    /// Small copies for the window preview, which is painted outside egui.
    preview_art: HashMap<String, Arc<image::RgbaImage>>,
    start_logo: Option<TextureHandle>,
    start_art: Option<::image::RgbaImage>,
    requested: HashMap<String, Instant>,
    icon_order: VecDeque<String>,
    icon_retry_at: Instant,
    icon_validated: HashMap<String, Instant>,
    icon_digests: HashMap<String, [u8; 32]>,
    last_wall_frame: SystemTime,
    shell_recovery: bool,
    battery_health: Option<u8>,
    appbar_height: i32,
    appbar_edge: Option<DockEdge>,
    appbar_retry_at: Option<Instant>,
    replacement_pending: bool,
    startup_restore_pending: bool,
    replacement_attempt_at: Instant,
    power: PowerState,
    audio: AudioState,
    net: NetState,
    radios: RadioSnapshot,
    brightness: Option<u8>,
    light: bool,
    system_light: bool,
    update: UpdateStatus,
    update_at: Instant,
    last_update_request: Option<Instant>,
    cancel_update: Arc<AtomicBool>,
    bus_tx: broadcast::Sender<Event>,
    hover: Spring,
    quick: Spring,
    quick_open: bool,
    media_tx: mpsc::Sender<platform::media::Command>,
    media_rx: mpsc::Receiver<Option<platform::media::NowPlaying>>,
    media_active: bool,
    media_retry_at: Instant,
    media: Option<platform::media::NowPlaying>,
    media_text_widths: controls::MediaTextWidths,
    media_measure_ppp: f32,
    pending_media_open: Option<(String, Instant, MediaOpenOrigin)>,
    media_artwork: Option<TextureHandle>,
    /// App whose icon stands for the playing video: the site's, or the browser.
    media_logo: Option<PathBuf>,
    /// Texture key of the playing site's own icon.
    media_site_icon: Option<String>,
    media_logo_at: Instant,
    /// Result of a picture-in-picture request that is still running.
    pip_rx: Option<mpsc::Receiver<Result<(), String>>>,
    welcome_open: bool,
    whats_new_open: bool,
    settings_open: bool,
    settings_visible: bool,
    settings_display_cache: Vec<platform::monitors::Mon>,
    settings_focus: bool,
    settings_tab: controls::SettingsTab,
    page: Page,
    panel_input: PanelInput,
    popup_x: Option<f32>,
    popup_dock: Option<Rect>,
    /// How far the user dragged the panels from their place beside the dock.
    panel_offset: Vec2,
    /// `panel_offset` minus the pointer position while a panel is dragged.
    panel_drag: Option<Vec2>,
    dock_drag: Option<Vec2>,
    last_panel: Rect,
    tooltip_rect: Option<Rect>,
    previews: preview::Preview,
    launcher_refreshed: Option<Instant>,
    wifi_tx: mpsc::SyncSender<wifi::Cmd>,
    bluetooth_tx: mpsc::SyncSender<bluetooth::Cmd>,
    launcher_tx: mpsc::SyncSender<()>,
    file_search_tx: mpsc::SyncSender<platform::file_search::Request>,
    file_search: FileSearchResult,
    file_search_id: u64,
    file_search_at: Instant,
    pending_file_search: Option<platform::file_search::Request>,
    wifi_list: WifiList,
    bluetooth_list: BluetoothList,
    launcher_apps: Vec<LauncherEntry>,
    catalogue_revision: u64,
    app_quiet: bool,
    app_no_previews: bool,
    launcher_loading: bool,
    launcher_previous_foreground: Option<isize>,
    launcher_opened_at: Option<Instant>,
    detail_refresh_at: Instant,
    audio_outputs: Vec<AudioOutput>,
    mag_x: f32,
    notice: Option<(String, Instant)>,
    brightness_at: Instant,
    startup: bool,
    startup_change: Option<mpsc::Receiver<Result<(), String>>>,
    save_at: Option<Instant>,
    save_notice: bool,
    shell_handle: Option<isize>,
    appbar_monitor: Option<(i32, i32, i32, i32)>,
    max_width: f32,
    item_offset: usize,
    launching: HashMap<String, Instant>,
    minimizing: HashMap<String, Instant>,
    dragging: Option<String>,
    last_centers: Vec<(String, f32)>,
    last_frame: Instant,
    last_place: (i32, i32, i32, i32),
    last_hit: Vec<crate::geometry::HitRegion>,
    visibility: crate::dock_features::Visibility,
    background_overlap: bool,
    last_overlap_scan: Instant,
    native_hidden: bool,
    extras_tx: mpsc::Sender<platform::dock_extras::Command>,
    extras_rx: mpsc::Receiver<platform::dock_extras::Update>,
    folder: Option<PathBuf>,
    destination_title: Option<String>,
    destination_request: u64,
    stack_paths: HashSet<String>,
    folder_entries: Vec<platform::dock_extras::Entry>,
    folder_animation_at: Instant,
    folder_error: Option<String>,
    recent_documents: Vec<platform::dock_extras::Entry>,
    recycle_count: Option<u64>,
    spring_hover: Option<(String, Instant, bool)>,
    badge_history: Vec<controls::NotificationActivity>,
    last_badges: HashMap<String, (usize, bool)>,
    frame_badges: HashMap<String, platform::notifications::Badge>,
    monitors: Vec<platform::monitors::Mon>,
    monitor_probe_at: Instant,
    repaint_budget_ns: Arc<AtomicU64>,
    monitors_at: Instant,
    native_widgets: bool,
    secondary_docks: HashMap<String, secondary_docks::SecondaryDock>,
    dock_model_generation: u64,
    notification_model: Vec<ItemData>,
    secondary_panel: Option<secondary_docks::SecondaryPanel>,
    gaming_active: bool,
    gaming_checked: Instant,
    identify_until: Option<Instant>,
    retry_release: Option<crate::update_state::Release>,
    foreground_cache: Option<(RECT, bool)>,
    top_bar_desktop_visible: bool,
    foreground_at: Instant,
    cursor_cache: Option<(i32, i32)>,
    glass_color: Option<[u8; 3]>,
    glass_color_at: Instant,
    glass_overlap: bool,
    badge_calculated_at: Instant,
    notification_ack_at: Instant,
    temporary_pins: Vec<PinnedApp>,
    downloads_path: Option<PathBuf>,
    last_unpin: Option<(usize, PinnedApp)>,
    frequent_apps: HashMap<String, (u32, PinnedApp)>,
    /// 0 = dock in place, 1 = fully past the screen edge.
    slide: Spring,
    tooltip_fade_at: Instant,
}

impl DockApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        rt: tokio::runtime::Handle,
        bus: Bus,
        rx: broadcast::Receiver<Event>,
        settings: Settings,
        safe_mode: bool,
        manual_launch: bool,
        icon_tx: mpsc::SyncSender<PathBuf>,
        site_icon_tx: mpsc::SyncSender<&'static str>,
        audio_tx: mpsc::SyncSender<AudioCmd>,
        radio_tx: mpsc::SyncSender<RadioCmd>,
        brightness_tx: mpsc::SyncSender<BrightnessCmd>,
        wifi_tx: mpsc::SyncSender<wifi::Cmd>,
        bluetooth_tx: mpsc::SyncSender<bluetooth::Cmd>,
        launcher_tx: mpsc::SyncSender<()>,
        file_search_tx: mpsc::SyncSender<platform::file_search::Request>,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        platform::set_resource_mode(
            settings.low_resource_mode || settings.performance_profile.constrained(),
            false,
        );
        platform::health_monitor::allow_exit(settings.exit_on_unresponsive && !safe_mode);
        platform::health_monitor::start(cc.egui_ctx.clone());
        controls::set_diagnostic_logging(settings.diagnostic_logging);
        let hwnd = match cc.window_handle()?.as_raw() {
            RawWindowHandle::Win32(h) => HWND(h.hwnd.get() as *mut c_void),
            _ => return Err("not a Win32 window".into()),
        };
        let media_active = settings.show_media
            || (settings.top_bar_enabled && settings.top_bar_media)
            || settings.cc_always_media
            || settings.shortcuts.enabled;
        let (media_tx, media_rx) = if media_active {
            platform::media::spawn(cc.egui_ctx.clone())
        } else {
            platform::media::inactive_channels()
        };
        platform::notifications::set_emergency_enabled(
            settings.emergency_restore || settings.mode == Mode::Replacement,
        );
        let (notification_tx, notification_rx) =
            platform::notifications::spawn(cc.egui_ctx.clone(), settings.show_notification_badges);
        let (native_switch_tx, native_switch_rx) =
            platform::native_quick::spawn(cc.egui_ctx.clone());
        let (extras_tx, extras_rx) = platform::dock_extras::spawn(cc.egui_ctx.clone());
        let _ = extras_tx.send(platform::dock_extras::Command::Recycle(
            settings.show_recycle_bin,
        ));
        appearance::style_window(hwnd);
        // Clip the unpainted startup surface before the first monitor resize.
        let _ = appearance::set_hit_regions(hwnd, &[]);
        platform::clickaway::set_dock(hwnd);
        // Wake the UI whenever any subsystem publishes; egui otherwise sleeps (zero idle CPU).
        let ctx = cc.egui_ctx.clone();
        let mut wake = bus.subscribe();
        let repaint_budget_ns = Arc::new(AtomicU64::new(33_333_334));
        let wake_budget = repaint_budget_ns.clone();
        rt.spawn(async move {
            loop {
                match wake.recv().await {
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {
                        let interval = Duration::from_nanos(wake_budget.load(Ordering::Relaxed));
                        platform::process_metrics::wake_request();
                        ctx.request_repaint_after(interval);
                        // One scheduled repaint drains all currently queued events on the UI receiver.
                        // This receiver is only a wake tap; batching does not discard UI events.
                        tokio::time::sleep(interval).await;
                        let mut pending = false;
                        for _ in 0..128 {
                            match wake.try_recv() {
                                Ok(_) | Err(broadcast::error::TryRecvError::Lagged(_)) => {
                                    pending = true
                                }
                                Err(_) => break,
                            }
                        }
                        // Ensure events arriving during the interval wake the UI too.
                        if pending {
                            platform::process_metrics::wake_request();
                            ctx.request_repaint();
                        }
                    }
                    Err(_) => break,
                }
            }
        });
        let system_light = platform::theme::read().unwrap_or(false);
        let light = match settings.theme {
            Theme::System => system_light,
            Theme::Light => true,
            Theme::Dark => false,
        };
        if let Some(root) = std::env::var_os("SystemRoot") {
            if let Ok(bytes) = std::fs::read(PathBuf::from(root).join("Fonts/segoeui.ttf")) {
                let mut fonts = FontDefinitions::default();
                fonts
                    .font_data
                    .insert("Segoe UI".into(), FontData::from_owned(bytes));
                fonts
                    .families
                    .entry(FontFamily::Proportional)
                    .or_default()
                    .insert(0, "Segoe UI".into());
                cc.egui_ctx.set_fonts(fonts);
            }
        }
        shell::set_confirmation_theme(light);
        cc.egui_ctx.set_visuals(if light {
            Visuals::light()
        } else {
            Visuals::dark()
        });
        platform::icons::set_rest_px(
            (settings.icon_size * cc.egui_ctx.pixels_per_point()).round() as u32,
        );
        let start_art = load_start_art();
        let start_logo = start_art
            .as_ref()
            .map(|art| start_texture(&cc.egui_ctx, art));
        let replacement_pending = settings.mode == Mode::Replacement;
        let startup_restore_pending = !replacement_pending && platform::taskbar::recovery_pending();
        let whats_new_open = !safe_mode && crate::startup_health::whats_new_pending();
        let welcome_open = manual_launch && !safe_mode && !whats_new_open && settings.show_welcome;
        let mut this = Self {
            hwnd,
            rx,
            settings,
            safe_mode,
            audio_consent: SessionConsent::default(),
            brightness_consent: SessionConsent::default(),
            icon_tx,
            site_icon_tx,
            audio_tx,
            radio_tx,
            native_switch_tx,
            native_switch_rx,
            native_switches: Default::default(),
            quick_acrylic: appearance::AcrylicBackdrop::with_wallpaper(
                appearance::PANEL_WALLPAPER_SHARE,
            ),
            quick_waiting: false,
            dock_acrylic: appearance::AcrylicBackdrop::with_wallpaper(
                appearance::PANEL_WALLPAPER_SHARE,
            ),
            settings_glass: Default::default(),
            welcome_glass: Default::default(),
            whats_new_glass: Default::default(),
            window_motion: Default::default(),
            newly_minimized: Vec::new(),
            restoring: None,
            last_front: None,
            resize_drag: None,
            fullscreen_active: false,
            brightness_tx,
            snapshot: Arc::new(Snapshot::default()),
            snapshot_received: false,
            notification_tx,
            notification_rx,
            notification_tracker: Default::default(),
            order: vec![],
            items: vec![],
            icons: HashMap::new(),
            preview_art: HashMap::new(),
            start_logo,
            start_art,
            requested: HashMap::new(),
            icon_order: VecDeque::new(),
            icon_retry_at: Instant::now(),
            icon_validated: HashMap::new(),
            icon_digests: HashMap::new(),
            last_wall_frame: SystemTime::now(),
            shell_recovery: false,
            battery_health: None,
            appbar_height: -1,
            appbar_edge: None,
            appbar_retry_at: None,
            replacement_pending,
            startup_restore_pending,
            replacement_attempt_at: Instant::now(),
            power: PowerState::default(),
            audio: AudioState::default(),
            net: NetState::default(),
            radios: RadioSnapshot::default(),
            brightness: None,
            light,
            system_light,
            update: if REPO.is_empty() {
                UpdateStatus::Unconfigured
            } else {
                UpdateStatus::Idle
            },
            update_at: Instant::now(),
            last_update_request: None,
            cancel_update: Arc::new(AtomicBool::new(false)),
            bus_tx: bus.sender(),
            hover: Spring::at(0.0),
            quick: Spring::at(0.0),
            quick_open: false,
            media_tx,
            media_rx,
            media_active,
            media_retry_at: Instant::now()
                .checked_sub(Duration::from_secs(15))
                .unwrap_or_else(Instant::now),
            media: None,
            media_text_widths: controls::MediaTextWidths::default(),
            media_measure_ppp: 0.0,
            pending_media_open: None,
            media_artwork: None,
            media_logo: None,
            media_site_icon: None,
            media_logo_at: Instant::now(),
            pip_rx: None,
            welcome_open,
            whats_new_open,
            settings_open: false,
            settings_visible: false,
            settings_display_cache: Vec::new(),
            settings_focus: false,
            settings_tab: controls::SettingsTab::default(),
            page: Page::Quick,
            panel_input: PanelInput::default(),
            popup_x: None,
            popup_dock: None,
            panel_offset: Vec2::ZERO,
            panel_drag: None,
            dock_drag: None,
            last_panel: Rect::NOTHING,
            tooltip_rect: None,
            previews: preview::Preview::new(),
            launcher_refreshed: None,
            wifi_tx,
            bluetooth_tx,
            launcher_tx,
            file_search_tx,
            file_search: FileSearchResult::default(),
            file_search_id: 0,
            file_search_at: Instant::now(),
            pending_file_search: None,
            wifi_list: WifiList::default(),
            bluetooth_list: BluetoothList::default(),
            launcher_apps: vec![],
            catalogue_revision: 0,
            app_quiet: false,
            app_no_previews: false,
            launcher_loading: false,
            launcher_previous_foreground: None,
            launcher_opened_at: None,
            detail_refresh_at: Instant::now(),
            audio_outputs: vec![],
            mag_x: 0.0,
            notice: None,
            brightness_at: Instant::now(),
            startup: platform::autostart::is_enabled(),
            startup_change: None,
            writer: crate::settings_writer::Writer::new(),
            activity: crate::performance::Activity::new(Instant::now()),
            activity_foreground: 0,
            integration_pause: None,
            pin_repair_rx: None,
            pin_import_rx: None,
            pin_import_status: None,
            environment: platform::process_metrics::environment(),
            environment_at: Instant::now(),
            presentation: false,
            preference_history: VecDeque::new(),
            desktop_preview: None,
            reverting_preview: false,
            launcher_deadline: None,
            save_at: None,
            save_notice: false,
            shell_handle: platform::taskbar::shell_handle(),
            appbar_monitor: None,
            max_width: 1200.0,
            item_offset: 0,
            launching: HashMap::new(),
            minimizing: HashMap::new(),
            dragging: None,
            last_centers: vec![],
            last_frame: Instant::now(),
            last_place: (0, 0, 0, 0),
            last_hit: vec![],
            visibility: Default::default(),
            background_overlap: false,
            last_overlap_scan: Instant::now()
                .checked_sub(Duration::from_secs(1))
                .unwrap_or_else(Instant::now),
            native_hidden: false,
            extras_tx,
            extras_rx,
            folder: None,
            destination_title: None,
            destination_request: 0,
            stack_paths: HashSet::new(),
            folder_entries: vec![],
            folder_animation_at: Instant::now(),
            folder_error: None,
            recent_documents: vec![],
            recycle_count: None,
            spring_hover: None,
            badge_history: vec![],
            last_badges: HashMap::new(),
            frame_badges: HashMap::new(),
            monitors: platform::monitors::list(),
            monitor_probe_at: Instant::now(),
            repaint_budget_ns,
            monitors_at: Instant::now(),
            native_widgets: platform::widgets::enabled(),
            secondary_docks: HashMap::new(),
            dock_model_generation: 0,
            notification_model: Vec::new(),
            secondary_panel: None,
            gaming_active: false,
            gaming_checked: Instant::now(),
            identify_until: None,
            retry_release: None,
            foreground_cache: None,
            top_bar_desktop_visible: false,
            foreground_at: Instant::now()
                .checked_sub(Duration::from_secs(5))
                .unwrap_or_else(Instant::now),
            cursor_cache: None,
            glass_color: None,
            glass_color_at: Instant::now()
                .checked_sub(Duration::from_secs(5))
                .unwrap_or_else(Instant::now),
            glass_overlap: false,
            badge_calculated_at: Instant::now()
                .checked_sub(Duration::from_secs(5))
                .unwrap_or_else(Instant::now),
            notification_ack_at: Instant::now()
                .checked_sub(Duration::from_secs(5))
                .unwrap_or_else(Instant::now),
            temporary_pins: Vec::new(),
            downloads_path: dirs::download_dir(),
            last_unpin: None,
            frequent_apps: HashMap::new(),
            slide: Spring::default(),
            tooltip_fade_at: Instant::now(),
        };
        this.refresh_monitor_selection();
        this.inspect_pins();
        this.rebuild(); // pinned icons exist even before window enumeration publishes
        platform::win_key::set_shortcuts(this.settings.shortcuts);
        this.sync_replacement_controls();
        if this.settings.auto_check_updates && !REPO.is_empty() {
            this.check_updates();
        }
        // Warm the existing asynchronous catalogue worker, without opening a window.
        if !this.safe_mode {
            this.refresh_launcher();
        }
        controls::record_startup_stage("Dock model initialized");
        Ok(this)
    }

    // ----- model -----
    fn desired(
        &self,
        order: &mut Vec<String>,
        monitor: Option<isize>,
        primary: bool,
        dock_slot: Option<u8>,
    ) -> Vec<ItemData> {
        let mut groups: HashMap<String, Vec<AppWindow>> = HashMap::new();
        let mut ordered: HashSet<String> = order.iter().cloned().collect();
        let additional = if primary && monitor.is_some() {
            secondary_docks::selected_monitors(
                &self.monitors,
                self.settings.monitor,
                self.settings.dock_display_count,
            )
        } else {
            Vec::new()
        };
        let visible_window = |w: &&AppWindow| {
            (!self.settings.current_desktop_only || w.current_desktop)
                && !self.settings.app_hidden(&w.exe)
                && monitor.is_none_or(|m| {
                    w.monitor_handle == m
                        || (primary
                            && !additional
                                .iter()
                                .any(|display| display.handle.0 as isize == w.monitor_handle))
                })
        };
        for w in self.snapshot.windows.iter().filter(|w| visible_window(w)) {
            let key = key_of(&w.exe);
            if ordered.insert(key.clone()) {
                order.push(key.clone());
            }
            groups.entry(key).or_default().push(w.clone());
        }
        let pin_visible = |pin: &&PinnedApp| {
            let assigned = self
                .settings
                .app_rule(&pin.path)
                .map_or(0, |r| r.pin_display);
            let available = self
                .settings
                .dock_display_count
                .min(self.monitors.len().max(1) as u8);
            let assigned = if assigned > available { 1 } else { assigned };
            dock_slot.is_none_or(|slot| assigned == 0 || slot == assigned)
        };
        let pins: Vec<&PinnedApp> = self
            .settings
            .pinned
            .iter()
            .chain(self.temporary_pins.iter())
            .filter(pin_visible)
            .collect();
        let pinned_keys: HashSet<String> = pins.iter().map(|p| key_of(&p.path)).collect();
        order.retain(|k| groups.contains_key(k) && !pinned_keys.contains(k));
        if self.settings.remember_running_order {
            let ranks: HashMap<_, _> = self
                .settings
                .remembered_running_order
                .iter()
                .enumerate()
                .map(|(i, k)| (k.as_str(), i))
                .collect();
            order.sort_by_cached_key(|key| ranks.get(key.as_str()).copied().unwrap_or(usize::MAX));
        }
        let mut out = vec![];
        for p in pins
            .into_iter()
            .filter(|p| !self.settings.app_hidden(&p.path))
        {
            let k = key_of(&p.path);
            out.push(ItemData {
                // Avoid inspecting remote network paths during UI reconciliation.
                kind: if (self.settings.folder_stacks && self.stack_paths.contains(&k))
                    || (self.settings.downloads_stack
                        && self
                            .downloads_path
                            .as_ref()
                            .is_some_and(|path| key_of(path) == k))
                {
                    ItemKind::Folder
                } else {
                    ItemKind::App
                },
                key: k.clone(),
                name: p.name.clone(),
                path: p.path.clone(),
                args: p.args.clone(),
                pinned: true,
                windows: groups.get(&k).cloned().unwrap_or_default(),
            });
        }
        for k in order.iter() {
            if !self.settings.show_running {
                break;
            }
            let ws = &groups[k];
            out.push(ItemData {
                kind: ItemKind::App,
                key: k.clone(),
                name: display_name(&ws[0].exe),
                path: ws[0].exe.clone(),
                args: String::new(),
                pinned: false,
                windows: ws.clone(),
            });
        }
        if self.settings.show_recent_apps {
            for p in self
                .settings
                .recent_apps
                .iter()
                .filter(|p| {
                    let k = key_of(&p.path);
                    !pinned_keys.contains(&k)
                        && !groups.contains_key(&k)
                        && !self.settings.app_hidden(&p.path)
                })
                .take(usize::from(self.settings.recent_app_limit))
            {
                out.push(ItemData {
                    kind: ItemKind::Recent,
                    key: key_of(&p.path),
                    name: p.name.clone(),
                    path: p.path.clone(),
                    args: p.args.clone(),
                    pinned: false,
                    windows: vec![],
                });
            }
        }
        if self.settings.show_frequent_apps {
            let mut frequent: Vec<_> = self.frequent_apps.values().collect();
            frequent.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
            let mut added = 0usize;
            for (_, pin) in frequent {
                let key = key_of(&pin.path);
                if self.settings.app_hidden(&pin.path) || out.iter().any(|item| item.key == key) {
                    continue;
                }
                out.push(ItemData {
                    kind: ItemKind::Recent,
                    key,
                    name: pin.name.clone(),
                    path: pin.path.clone(),
                    args: pin.args.clone(),
                    pinned: false,
                    windows: Vec::new(),
                });
                added += 1;
                if added >= usize::from(self.settings.recent_app_limit) {
                    break;
                }
            }
        }
        if self.settings.downloads_stack {
            if let Some(path) = self.downloads_path.as_ref() {
                let key = key_of(path);
                if !out.iter().any(|item| item.key == key) {
                    out.push(ItemData {
                        kind: ItemKind::Folder,
                        key,
                        name: "Downloads".into(),
                        path: path.clone(),
                        args: String::new(),
                        pinned: false,
                        windows: Vec::new(),
                    });
                }
            }
        }
        if self.settings.show_minimized_windows {
            for w in self
                .snapshot
                .windows
                .iter()
                .filter(|w| visible_window(w))
                .filter(|w| w.minimized)
                .take(usize::from(self.settings.minimized_window_limit))
            {
                out.push(ItemData {
                    kind: ItemKind::Minimized,
                    key: format!("minimized:{}", w.hwnd),
                    name: w.title.clone(),
                    path: w.exe.clone(),
                    args: String::new(),
                    pinned: false,
                    windows: vec![w.clone()],
                });
            }
        }
        if self.settings.task_view_button {
            out.push(ItemData {
                kind: ItemKind::TaskView,
                key: "desktopui:task-view".into(),
                name: if self.settings.task_view_action == 1 {
                    "Show desktop".into()
                } else {
                    "Window overview".into()
                },
                path: PathBuf::new(),
                args: String::new(),
                pinned: false,
                windows: vec![],
            });
        }
        if self.settings.show_recycle_bin {
            out.push(ItemData {
                kind: ItemKind::Recycle,
                key: "desktopui:recycle".into(),
                name: "Recycle Bin".into(),
                path: PathBuf::from("shell:RecycleBinFolder"),
                args: String::new(),
                pinned: false,
                windows: vec![],
            });
        }
        out
    }

    fn rebuild(&mut self) {
        self.dock_model_generation = self.dock_model_generation.wrapping_add(1);
        if self.settings.remember_running_order && !self.safe_mode {
            let mut known: HashSet<_> = self
                .settings
                .remembered_running_order
                .iter()
                .cloned()
                .collect();
            let mut changed = false;
            for window in &self.snapshot.windows {
                let key = key_of(&window.exe);
                if self.settings.remembered_running_order.len() >= 128 {
                    break;
                }
                if known.insert(key.clone()) {
                    self.settings.remembered_running_order.push(key);
                    changed = true;
                }
            }
            if changed && self.save_at.is_none() {
                self.save_at = Some(Instant::now());
            }
        }
        // The notification center represents applications across all docks.
        self.notification_model = self.desired(&mut Vec::new(), None, true, None);

        let filter = if self.monitors.len() > 1
            && self.settings.dock_display_count > 1
            && self.settings.per_display_windows
        {
            self.monitors
                .get(self.settings.monitor)
                .map(|m| m.handle.0 as isize)
        } else {
            None
        };
        let mut order = std::mem::take(&mut self.order);
        let desired = self.desired(&mut order, filter, true, Some(1));
        self.order = order;
        let old_keys: Vec<String> = self.items.iter().map(|i| i.key.clone()).collect();
        let mut old: HashMap<String, AnimItem> = std::mem::take(&mut self.items)
            .into_iter()
            .map(|i| (i.key.clone(), i))
            .collect();
        let mut new = Vec::with_capacity(desired.len());
        for d in desired {
            let mut it = old.remove(&d.key).unwrap_or_else(|| {
                let mut item = AnimItem::new(&d.key);
                if !self.settings.animate_icon_entrance {
                    item.presence = Spring::at(1.0);
                }
                item
            });
            it.apply(d);
            it.cache_appearance(&self.settings);
            it.alive = true;
            new.push(it);
        }
        for (idx, k) in old_keys.iter().enumerate() {
            if let Some(mut it) = old.remove(k) {
                if !self.settings.animate_icon_exit {
                    continue;
                }
                it.alive = false;
                it.windows.clear();
                let at = idx.min(new.len());
                new.insert(at, it);
            }
        }
        self.items = new;
        self.request_missing_dock_icons();
    }

    fn request_icon(&mut self, path: PathBuf) {
        let key = key_of(&path);
        if (self.icons.contains_key(&key)
            && self
                .icon_validated
                .get(&key)
                .is_some_and(|at| at.elapsed() < Duration::from_secs(300)))
            || self
                .requested
                .get(&key)
                .is_some_and(|at| at.elapsed() < Duration::from_secs(30))
        {
            return;
        }
        if self.requested.len() < 512 && self.icon_tx.try_send(path).is_ok() {
            self.requested.insert(key, Instant::now());
        }
    }

    fn request_missing_dock_icons(&mut self) {
        self.requested
            .retain(|_, at| at.elapsed() < Duration::from_secs(30));
        let paths: Vec<_> = self
            .items
            .iter()
            .filter(|it| it.alive && it.kind != ItemKind::TaskView)
            .map(|it| it.path.clone())
            .collect();
        for path in paths {
            self.request_icon(path);
        }
        let custom: Vec<_> = self
            .settings
            .app_rules
            .iter()
            .filter_map(|r| self.settings.custom_icon(&r.app).map(|p| p.to_owned()))
            .collect();
        for path in custom {
            self.request_icon(path);
        }
    }

    /// Icon source for a video: the site's own installed app if there is one,
    /// otherwise the browser playing it. Music keeps its cover.
    fn find_media_logo(&self) -> Option<PathBuf> {
        let media = self.media.as_ref()?;
        media.pip_browser()?;
        let installed = media.site.and_then(|site| {
            self.launcher_apps
                .iter()
                .find(|app| app.name.eq_ignore_ascii_case(site))
                .map(|app| app.target.clone())
        });
        installed
            .or_else(|| {
                [2, 1].into_iter().find_map(|rank| {
                    self.snapshot
                        .windows
                        .iter()
                        .find(|w| media.window_match_rank(w) == rank)
                        .map(|w| w.exe.clone())
                })
            })
            .or_else(|| {
                let exe = media.pip_browser()?;
                self.snapshot
                    .windows
                    .iter()
                    .find(|w| {
                        w.exe
                            .file_name()
                            .is_some_and(|n| n.eq_ignore_ascii_case(exe))
                    })
                    .map(|w| w.exe.clone())
            })
    }

    /// Ask for the playing site's own icon. Music keeps its cover, so there the
    /// icon only fills in when a track has none.
    fn request_site_icon(&mut self) {
        let site = self
            .media
            .as_ref()
            .filter(|m| m.pip_browser().is_some() || m.artwork.is_none())
            .and_then(|m| m.site)
            .filter(|_| !self.safe_mode);
        self.media_site_icon = site.map(crate::site_icons::key);
        let (Some(site), Some(key)) = (site, self.media_site_icon.clone()) else {
            return;
        };
        let waiting = self
            .requested
            .get(&key)
            .is_some_and(|at| at.elapsed() < Duration::from_secs(30));
        // Asked again now and then so a resized dock gets a sharp copy.
        let current = self.icons.contains_key(&key)
            && self
                .icon_validated
                .get(&key)
                .is_some_and(|at| at.elapsed() < Duration::from_secs(300));
        if !waiting && !current && self.site_icon_tx.try_send(site).is_ok() {
            self.requested.insert(key, Instant::now());
        }
    }

    /// What the media players show: a logo for videos, the cover for music.
    pub(crate) fn media_picture(&self) -> Option<&TextureHandle> {
        self.media_site_icon
            .as_ref()
            .and_then(|key| self.icons.get(key))
            .or_else(|| {
                self.media_logo
                    .as_ref()
                    .and_then(|path| self.icons.get(&key_of(path)))
            })
            .or(self.media_artwork.as_ref())
    }

    fn request_picture_in_picture(&mut self, ctx: &Context) {
        let Some((media, exe)) = self
            .media
            .as_ref()
            .and_then(|m| m.pip_browser().map(|exe| (m, exe)))
        else {
            return;
        };
        if self.safe_mode || self.pip_rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::sync_channel(1);
        let (title, ctx) = (media.title.clone(), ctx.clone());
        self.pip_rx = Some(rx);
        std::thread::spawn(move || {
            let result = platform::browser_media::toggle_picture_in_picture(exe, &title);
            let _ = tx.send(result.map_err(|error| error.to_string()));
            ctx.request_repaint();
        });
    }

    fn finish_picture_in_picture(&mut self) {
        let Some(rx) = &self.pip_rx else {
            return;
        };
        let result = match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err("the request stopped".to_owned()),
            Ok(result) => result,
        };
        self.pip_rx = None;
        if let Err(error) = result {
            tracing::warn!("Picture-in-picture failed: {error}");
            self.notify("Picture-in-picture is not available for this video.".into());
        }
    }

    fn import_taskbar_pins(&mut self, ctx: &Context) {
        if self.safe_mode || self.pin_import_rx.is_some() {
            return;
        }
        if self.settings.lock_dock_layout {
            self.report_pin_import(
                "Dock layout is locked. Unlock it in General → Startup & Maintenance.".into(),
            );
            return;
        }
        if self.desktop_preview.is_some() {
            self.report_pin_import("Keep or revert the layout preview first.".into());
            return;
        }
        let (tx, rx) = mpsc::sync_channel(1);
        let (apps, ctx) = (self.launcher_apps.clone(), ctx.clone());
        self.pin_import_rx = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(platform::taskbar_pins::read(apps));
            ctx.request_repaint();
        });
        self.report_pin_import("Looking for your pinned taskbar apps…".into());
    }

    fn finish_pin_import(&mut self) {
        let Some(rx) = &self.pin_import_rx else {
            return;
        };
        let result = match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err(anyhow::anyhow!("the request stopped")),
            Ok(result) => result,
        };
        self.pin_import_rx = None;
        let mut found = match result {
            Ok(found) => found,
            Err(error) => {
                tracing::warn!("Taskbar pin import failed: {error:#}");
                self.report_pin_import("Your pinned taskbar apps could not be read.".into());
                return;
            }
        };
        // Either can change while the pins are being read.
        if self.settings.lock_dock_layout || self.desktop_preview.is_some() {
            self.report_pin_import("The dock layout changed. Import again when ready.".into());
            return;
        }
        let (mut added, mut present) = (0, 0);
        for pin in std::mem::take(&mut found.pins) {
            let key = key_of(&pin.path);
            if self.settings.pinned.iter().any(|p| key_of(&p.path) == key) {
                present += 1;
                continue;
            }
            self.temporary_pins.retain(|p| key_of(&p.path) != key);
            self.settings.pinned.push(pin);
            added += 1;
        }
        if added > 0 {
            self.inspect_pins();
            self.queue_preference_save();
            self.rebuild();
        }
        self.report_pin_import(platform::taskbar_pins::summary(added, present, &found));
    }

    /// The welcome window has no notice area, so it shows the status itself.
    fn report_pin_import(&mut self, message: String) {
        self.pin_import_status = Some(message.clone());
        self.notify(message);
    }

    fn trim_icon_cache(&mut self) {
        // Keep all dock items, and a bounded number of recently loaded other icons.
        let constrained = self.settings.low_resource_mode
            || self.settings.performance_profile.constrained()
            || self.activity.user_idle
            || self.environment.memory_constrained
            || self.environment.remote
            || self.power.battery_saver;
        let limit = if constrained { 96 } else { 256 };
        let byte_limit = if constrained {
            20 * 1024 * 1024
        } else {
            64 * 1024 * 1024
        };
        let bytes = |texture: &TextureHandle| {
            let [w, h] = texture.size();
            w.saturating_mul(h).saturating_mul(4)
        };
        let mut total_bytes = self.icons.values().map(bytes).sum::<usize>();
        let mut live: HashSet<_> = self
            .items
            .iter()
            .filter(|it| it.alive)
            .map(|it| key_of(&it.path))
            .collect();
        live.extend(self.media_logo.as_ref().map(|path| key_of(path)));
        live.extend(self.media_site_icon.clone());
        if self.settings.dock_display_count > 1 {
            live.extend(self.snapshot.windows.iter().map(|w| key_of(&w.exe)));
        }
        live.extend(
            self.settings
                .app_rules
                .iter()
                .filter_map(|r| self.settings.custom_icon(&r.app))
                .map(key_of),
        );
        let mut inspected = 0;
        let count = self.icon_order.len();
        while (self.icons.len() > limit || total_bytes > byte_limit) && inspected < count {
            let Some(key) = self.icon_order.pop_front() else {
                break;
            };
            if live.contains(&key) {
                self.icon_order.push_back(key);
            } else {
                if let Some(texture) = self.icons.remove(&key) {
                    total_bytes = total_bytes.saturating_sub(bytes(&texture));
                }
                self.icon_validated.remove(&key);
                self.icon_digests.remove(&key);
                self.preview_art.remove(&key);
            }
            inspected += 1;
        }
    }

    fn queue_preference_save(&mut self) {
        if !self.safe_mode && self.desktop_preview.is_none() && !crate::startup_health::panicked() {
            self.save_at = Some(Instant::now());
        }
    }

    fn save_preferences(&mut self) {
        if self.safe_mode || self.desktop_preview.is_some() || crate::startup_health::panicked() {
            return;
        }
        let announce = std::mem::take(&mut self.save_notice);
        self.writer.queue(self.settings.clone(), announce);
        self.save_at = None;
    }

    // A few explicit transitions need a bounded wait. They still share the
    // rolling budget; only normal application exit has a reserved final save.
    fn flush_preferences(&mut self, final_exit: bool) -> bool {
        if self.safe_mode || self.desktop_preview.is_some() || crate::startup_health::panicked() {
            return false;
        }
        self.save_at = None;
        self.save_notice = false;
        let result = if final_exit {
            self.writer.flush_final(self.settings.clone())
        } else {
            self.writer.flush(self.settings.clone())
        };
        if let Err(e) = result {
            tracing::warn!("save settings: {e}");
            self.notify(format!("Settings not yet saved: {e}"));
            false
        } else {
            true
        }
    }

    fn inspect_pins(&self) {
        if self.settings.folder_stacks {
            let _ = self.extras_tx.send(platform::dock_extras::Command::Inspect(
                self.settings
                    .pinned
                    .iter()
                    .map(|p| p.path.clone())
                    .collect(),
            ));
        }
    }
    fn pin(&mut self, name: String, path: PathBuf, args: String) {
        if self.settings.lock_dock_layout {
            self.notify(
                "Dock layout is locked. Unlock it in General → Startup & Maintenance.".into(),
            );
            return;
        }
        let k = key_of(&path);
        if self.settings.pinned.iter().any(|p| key_of(&p.path) == k) {
            return;
        }
        self.temporary_pins.retain(|p| key_of(&p.path) != k);
        self.settings.pinned.push(PinnedApp { name, path, args });
        self.inspect_pins();
        self.queue_preference_save();
        self.rebuild();
    }

    fn unpin_key(&mut self, key: &str) {
        if self.settings.lock_dock_layout {
            self.notify(
                "Dock layout is locked. Unlock it in General → Startup & Maintenance.".into(),
            );
            return;
        }
        self.temporary_pins.retain(|p| key_of(&p.path) != key);
        if let Some(index) = self
            .settings
            .pinned
            .iter()
            .position(|p| key_of(&p.path) == key)
        {
            let pin = self.settings.pinned.remove(index);
            if self.settings.undo_unpin {
                self.last_unpin = Some((index, pin));
            }
            self.queue_preference_save();
        }
        self.rebuild();
    }

    fn undo_last_unpin(&mut self) {
        if self.settings.lock_dock_layout {
            self.notify(
                "Dock layout is locked. Unlock it in General → Startup & Maintenance.".into(),
            );
            return;
        }
        if let Some((index, pin)) = self.last_unpin.take() {
            if !self
                .settings
                .pinned
                .iter()
                .any(|p| key_of(&p.path) == key_of(&pin.path))
            {
                self.settings
                    .pinned
                    .insert(index.min(self.settings.pinned.len()), pin);
                self.inspect_pins();
                self.queue_preference_save();
                self.rebuild();
            }
        }
    }

    fn window_monitor(&self, window: &AppWindow) -> Option<&platform::monitors::Mon> {
        self.monitors
            .iter()
            .find(|mon| mon.handle.0 as isize == window.monitor_handle)
            .or_else(|| self.monitors.get(self.settings.monitor))
    }

    fn capture_placement(&self, window: &AppWindow) -> Option<crate::settings::SavedWindow> {
        let rect = shell::normal_window_rect(window)?;
        let monitor = self.window_monitor(window)?;
        let work = monitor.work;
        let width = (work.right - work.left).max(1) as f32;
        let height = (work.bottom - work.top).max(1) as f32;
        let w = ((rect.right - rect.left) as f32 / width).clamp(0.03, 1.0);
        let h = ((rect.bottom - rect.top) as f32 / height).clamp(0.03, 1.0);
        let placement = crate::settings::SavedWindow {
            device: monitor.identity(),
            bounds: [
                ((rect.left - work.left) as f32 / width).clamp(0.0, 1.0 - w),
                ((rect.top - work.top) as f32 / height).clamp(0.0, 1.0 - h),
                w,
                h,
            ],
        };
        placement.valid().then_some(placement)
    }

    fn apply_window_placement(
        &self,
        window: &AppWindow,
        placement: &crate::settings::SavedWindow,
    ) -> bool {
        if !placement.valid() || self.safe_mode {
            return false;
        }
        let Some(monitor) = self
            .monitors
            .iter()
            .find(|mon| mon.matches_device(&placement.device))
            .or_else(|| self.window_monitor(window))
        else {
            return false;
        };
        let work = monitor.work;
        let dw = (work.right - work.left).max(1);
        let dh = (work.bottom - work.top).max(1);
        let [x, y, w, h] = placement.bounds;
        let width = ((dw as f32 * w).round() as i32).clamp(1, dw);
        let height = ((dh as f32 * h).round() as i32).clamp(1, dh);
        let left = work.left + ((dw as f32 * x).round() as i32).clamp(0, dw - width);
        let top = work.top + ((dh as f32 * y).round() as i32).clamp(0, dh - height);
        shell::place_normal_window(
            window,
            RECT {
                left,
                top,
                right: left + width,
                bottom: top + height,
            },
        )
    }

    fn application_window_action(
        &mut self,
        action: WindowAction,
        path: &std::path::Path,
        windows: &[AppWindow],
    ) {
        if let WindowAction::Startup(enable) = action {
            if self.safe_mode || !self.settings.startup_app_actions {
                return;
            }
            if !self.confirm_system_change(
                "Change application startup",
                if enable {
                    "Add an application shortcut to your Windows Startup folder."
                } else {
                    "Remove DesktopUI's application startup shortcut, if present."
                },
            ) {
                return;
            }
            let path = path.to_owned();
            let tx = self.bus_tx.clone();
            std::thread::spawn(move || {
                let message = match shell::set_app_startup(&path, enable) {
                    Ok(()) => {
                        if enable {
                            "App shortcut added to your Windows Startup folder.".into()
                        } else {
                            "DesktopUI's app startup shortcut was removed (if present).".into()
                        }
                    }
                    Err(error) => format!("Could not change app sign-in shortcut: {error}"),
                };
                let _ = tx.send(Event::Notice(message));
            });
            return;
        }
        if matches!(action, WindowAction::RestoreAll) {
            for window in windows.iter().filter(|w| w.minimized) {
                shell::restore_window(window);
            }
            return;
        }
        if matches!(action, WindowAction::MinimizeAll) {
            for window in windows.iter().filter(|w| w.current_desktop && !w.minimized) {
                shell::minimize_window(window);
            }
            return;
        }
        if !self.settings.window_placement_actions || self.safe_mode {
            return;
        }
        let window = windows
            .iter()
            .find(|w| w.hwnd == self.snapshot.foreground && w.current_desktop && !w.minimized)
            .or_else(|| windows.iter().find(|w| w.current_desktop && !w.minimized));
        let Some(window) = window else {
            self.notify("Restore a window before arranging it.".into());
            return;
        };
        let success = match action {
            WindowAction::Remember => {
                if let Some(placement) = self.capture_placement(window) {
                    let key = key_of(path);
                    if let Some(rule) = self
                        .settings
                        .app_rules
                        .iter_mut()
                        .find(|r| key_of(&r.app) == key)
                    {
                        rule.saved_window = Some(placement);
                    } else if self.settings.app_rules.len() < 128 {
                        self.settings.app_rules.push(crate::settings::AppRule {
                            app: path.to_owned(),
                            saved_window: Some(placement),
                            ..Default::default()
                        });
                    } else {
                        self.notify("Application rule limit reached.".into());
                        return;
                    }
                    self.save_preferences();
                    self.notify("Window position saved. Turn on Restore saved position for new windows in application rules to automate it.".into());
                    return;
                }
                false
            }
            WindowAction::RestorePlacement => self
                .settings
                .app_rule(path)
                .and_then(|r| r.saved_window.as_ref())
                .is_some_and(|placement| self.apply_window_placement(window, placement)),
            WindowAction::MoveNextDisplay => {
                if let Some(mut placement) = self.capture_placement(window) {
                    if self.monitors.len() > 1 {
                        let source = self
                            .monitors
                            .iter()
                            .position(|m| m.matches_device(&placement.device))
                            .unwrap_or(0);
                        placement.device =
                            self.monitors[(source + 1) % self.monitors.len()].identity();
                        self.apply_window_placement(window, &placement)
                    } else {
                        false
                    }
                } else {
                    false
                }
            }
            WindowAction::TileLeft | WindowAction::TileRight => {
                if let Some(monitor) = self.window_monitor(window) {
                    let placement = crate::settings::SavedWindow {
                        device: monitor.identity(),
                        bounds: [
                            if matches!(action, WindowAction::TileLeft) {
                                0.0
                            } else {
                                0.5
                            },
                            0.0,
                            0.5,
                            1.0,
                        ],
                    };
                    self.apply_window_placement(window, &placement)
                } else {
                    false
                }
            }
            _ => false,
        };
        if !success {
            self.notify("Window could not be arranged. Use a normal, non-maximized window on the current desktop and try again.".into());
        }
        platform::winwatch::refresh();
    }

    fn window_action_choices(
        &self,
        path: &std::path::Path,
        windows: &[AppWindow],
    ) -> Vec<(&'static str, WindowAction)> {
        let mut choices = Vec::new();
        if self.settings.startup_app_actions
            && !self.safe_mode
            && path.is_absolute()
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        {
            choices.push((
                "Open executable at sign-in (no arguments)",
                WindowAction::Startup(true),
            ));
            choices.push((
                "Remove DesktopUI sign-in shortcut",
                WindowAction::Startup(false),
            ));
        }
        if self.settings.restore_group_actions {
            if windows.iter().any(|w| w.minimized && w.current_desktop) {
                choices.push(("Restore minimized windows", WindowAction::RestoreAll));
            }
            if windows.iter().any(|w| !w.minimized && w.current_desktop) {
                choices.push(("Minimize app windows", WindowAction::MinimizeAll));
            }
        }
        if self.settings.window_placement_actions
            && !self.safe_mode
            && windows.iter().any(|w| !w.minimized && w.current_desktop)
        {
            choices.push(("Remember front window position", WindowAction::Remember));
            if self
                .settings
                .app_rule(path)
                .is_some_and(|r| r.saved_window.is_some())
            {
                choices.push((
                    "Restore saved window position",
                    WindowAction::RestorePlacement,
                ));
            }
            if self.monitors.len() > 1 {
                choices.push((
                    "Move front window to next display",
                    WindowAction::MoveNextDisplay,
                ));
            }
            choices.push(("Tile front window left", WindowAction::TileLeft));
            choices.push(("Tile front window right", WindowAction::TileRight));
        }
        choices
    }

    fn cycle_windows(windows: &[AppWindow], foreground: isize, forward: bool) {
        if windows.is_empty() {
            return;
        }
        let index = windows.iter().position(|w| w.hwnd == foreground);
        let index = match index {
            Some(i) if forward => (i + 1) % windows.len(),
            Some(i) => (i + windows.len() - 1) % windows.len(),
            None if forward => 0,
            None => windows.len() - 1,
        };
        shell::activate_window(&windows[index]);
    }

    fn pin_dropped(&mut self, p: PathBuf) {
        if p.extension()
            .map_or(false, |e| e.eq_ignore_ascii_case("lnk"))
        {
            if let Some((t, a)) = shell::resolve_lnk(&p) {
                let n = display_name(&t);
                self.pin(n, t, a);
                return;
            }
        }
        let n = display_name(&p);
        self.pin(n, p, String::new());
    }

    fn open_dropped_file(
        &mut self,
        app: &std::path::Path,
        args: &str,
        kind: ItemKind,
        file: PathBuf,
    ) {
        if kind == ItemKind::Folder {
            if !self.safe_mode && self.settings.stack_drop_copy {
                if self
                    .extras_tx
                    .send(platform::dock_extras::Command::CopyToFolder(
                        app.to_owned(),
                        file,
                    ))
                    .is_ok()
                {
                    self.notify("Copying file to folder…".into());
                } else {
                    self.notify(
                        "Folder worker unavailable. Open the folder in Explorer to copy the file."
                            .into(),
                    );
                }
            } else {
                self.notify(
                    "Enable Copy dropped files to folder stacks in Dock Items to use this action."
                        .into(),
                );
            }
            return;
        }
        if !matches!(kind, ItemKind::App | ItemKind::Recent)
            || !args.is_empty()
            || !app.is_absolute()
            || !file.is_absolute()
            || !matches!(app.components().next(), Some(std::path::Component::Prefix(prefix)) if matches!(prefix.kind(), std::path::Prefix::Disk(_)))
            || !app
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
            || !self
                .settings
                .app_rule(app)
                .is_some_and(|rule| rule.accept_files)
        {
            self.notify("File drop unavailable for this app. Enable Open dropped files with this app in the application rules for a compatible desktop executable without launch arguments.".into());
            return;
        }
        // A separate OS argument preserves spaces and quotes without interpreting
        // the dropped path as a command or modifying the source file.
        let app = app.to_owned();
        let tx = self.bus_tx.clone();
        std::thread::spawn(move || {
            let launched = (|| -> std::io::Result<()> {
                let (_app_guard, _executable) = crate::protected_storage::open_read(&app)?;
                let (_source_guard, source) = crate::protected_storage::open_read(&file)?;
                drop(source);
                std::process::Command::new(app).arg(file).spawn()?;
                Ok(())
            })();
            if let Err(error) = launched {
                let _ = tx.send(Event::Notice(format!(
                    "Could not open dropped file: {error}"
                )));
            }
        });
    }

    fn drain(&mut self, ctx: &Context) {
        let mut latest_snapshot = None;
        let started = Instant::now();
        for i in 0..128 {
            if i > 0 && started.elapsed() >= Duration::from_millis(3) {
                break;
            }
            let event = self.rx.try_recv();
            if event.is_ok() {
                platform::process_metrics::event();
            }
            match event {
                Ok(Event::Windows(s)) => latest_snapshot = Some(s),
                Ok(Event::Minimizing(window)) => {
                    if self.newly_minimized.len() < 32 {
                        self.newly_minimized.push(window);
                    }
                }
                Ok(Event::Power(p)) => self.power = p,
                Ok(Event::Audio(a)) => self.audio = a,
                Ok(Event::Net(n)) => self.net = n,
                Ok(Event::Radios(r)) => {
                    let wifi_changed = self.radios.wifi != r.wifi;
                    let bt_changed = self.radios.bluetooth != r.bluetooth;
                    self.radios = r;
                    if self.quick_open && self.page == Page::Wifi && wifi_changed {
                        if self.radios.wifi == Some(true) {
                            self.scan_wifi();
                        } else if self.radios.wifi == Some(false) {
                            self.wifi_list = WifiList::default();
                            self.panel_input.clear_sensitive();
                        }
                    }
                    if self.quick_open && self.page == Page::Bluetooth && bt_changed {
                        if self.radios.bluetooth == Some(true) {
                            self.scan_bluetooth();
                        } else if self.radios.bluetooth == Some(false) {
                            self.bluetooth_list = BluetoothList::default();
                        }
                    }
                }
                Ok(Event::WifiList(list)) => self.wifi_list = list,
                Ok(Event::BluetoothList(list)) => self.bluetooth_list = list,
                Ok(Event::FileSearch(result)) => {
                    if result.request == self.file_search_id
                        && ((self.quick_open && self.page == Page::Launcher)
                            || self.secondary_panel.is_some())
                    {
                        self.file_search = result;
                    }
                }
                Ok(Event::Launcher(apps)) => {
                    if self.launcher_apps != apps {
                        self.launcher_apps = apps;
                        self.catalogue_revision = self.catalogue_revision.wrapping_add(1);
                        // Pending or failed icons retry through the bounded backoff.
                        self.request_missing_dock_icons();
                    }
                    self.launcher_loading = false;
                    self.launcher_deadline = None;
                    self.launcher_refreshed = Some(Instant::now());
                }
                Ok(Event::AudioOutputs(list)) => self.audio_outputs = list,
                Ok(Event::Brightness(monitor, b)) => {
                    if monitor == self.settings.monitor {
                        self.brightness = b;
                    }
                }
                Ok(Event::TaskbarConflicts(found)) => {
                    if let Some(message) = controls::update_background_conflicts(found) {
                        self.notify(message);
                    }
                }
                Ok(Event::Notice(s)) => self.notify(s),
                Ok(Event::Theme { light }) => {
                    self.system_light = light;
                    self.apply_theme(ctx);
                }
                Ok(Event::BatteryHealth(h)) => self.battery_health = h,
                Ok(Event::ClickAway) => {
                    if self.page != Page::Launcher {
                        self.close_panel();
                    }
                }
                Ok(Event::Shortcut(crate::shortcuts::ShortcutAction::Launcher)) => {
                    if self.settings.shortcuts.enabled && !self.safe_mode {
                        self.toggle_launcher();
                    }
                }
                Ok(Event::Shortcut(action)) => {
                    if self.settings.shortcuts.enabled && !self.safe_mode {
                        self.media_shortcut(action);
                    }
                }
                Ok(Event::WindowsKeyError(message)) => {
                    if self.settings.windows_key_enabled() {
                        self.notify(message);
                    }
                }
                Ok(Event::UpdateStatus(status)) => {
                    if matches!(self.update, UpdateStatus::Checking)
                        && matches!(
                            status,
                            UpdateStatus::Current
                                | UpdateStatus::Available(_)
                                | UpdateStatus::Failed(_)
                        )
                    {
                        let now =
                            unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
                        self.settings.last_update_check = format!(
                            "{:04}-{:02}-{:02} {:02}:{:02}{}",
                            now.wYear,
                            now.wMonth,
                            now.wDay,
                            now.wHour,
                            now.wMinute,
                            if matches!(status, UpdateStatus::Failed(_)) {
                                " (failed)"
                            } else {
                                ""
                            }
                        );
                        if !self.safe_mode && self.save_at.is_none() {
                            self.save_at = Some(Instant::now());
                        }
                    }
                    if matches!(
                        status,
                        UpdateStatus::InstallerOpen
                            | UpdateStatus::Finished(_)
                            | UpdateStatus::Current
                    ) {
                        self.retry_release = None;
                    }
                    if let UpdateStatus::Failed(message) = &status {
                        controls::record_diagnostic(&format!("Update failed: {message}"));
                    }
                    if !matches!(self.update, UpdateStatus::Cancelling)
                        || !matches!(status, UpdateStatus::Downloading { .. })
                    {
                        if let UpdateStatus::Available(release) = &status {
                            let newer = semver::Version::parse(&release.version)
                                .ok()
                                .zip(semver::Version::parse(env!("CARGO_PKG_VERSION")).ok())
                                .is_some_and(|(target, installed)| target > installed);
                            if newer
                                && self.settings.update_notifications
                                && !self.quiet_now()
                                && !self.safe_mode
                            {
                                self.notify(format!(
                                    "DesktopUI {} available · Open dock notifications",
                                    release.version
                                ));
                            }
                        }
                        self.update = status;
                    }
                }
                Ok(Event::Icon { key, size, rgba }) => {
                    if size == [0, 0] {
                        // Failed extraction: remove stale texture but keep
                        // the request backoff so failures cannot spin.
                        self.icons.remove(&key);
                        self.preview_art.remove(&key);
                        self.icon_validated.remove(&key);
                        self.icon_digests.remove(&key);
                        self.icon_order.retain(|k| k != &key);
                        continue;
                    }
                    self.requested.remove(&key);
                    self.icon_validated.insert(key.clone(), Instant::now());
                    self.icon_order.retain(|k| k != &key);
                    self.icon_order.push_back(key.clone());
                    // Revalidation of an unchanged icon must not upload a new
                    // GPU texture or allocate a second image.
                    use sha2::{Digest, Sha256};
                    let mut hash = Sha256::new();
                    hash.update(size[0].to_le_bytes());
                    hash.update(size[1].to_le_bytes());
                    hash.update(rgba.as_slice());
                    let digest: [u8; 32] = hash.finalize().into();
                    if self.icon_digests.get(&key) != Some(&digest)
                        || !self.icons.contains_key(&key)
                    {
                        let img = ColorImage::from_rgba_premultiplied(size, &rgba);
                        if let Some(art) = preview::small_artwork(size, &rgba) {
                            self.preview_art.insert(key.clone(), Arc::new(art));
                        }
                        self.icons.insert(
                            key.clone(),
                            ctx.load_texture(key.clone(), img, controls::ICON_TEXTURE),
                        );
                        self.icon_digests.insert(key, digest);
                    }
                }
                Err(TryRecvError::Lagged(_)) => {
                    ctx.request_repaint();
                }
                Err(_) => break,
            }
        }
        if !self.rx.is_empty() {
            ctx.request_repaint_after(self.animation_interval());
        }
        let initial_snapshot = !self.snapshot_received;
        if latest_snapshot
            .as_ref()
            .is_some_and(|s| !s.windows.is_empty())
        {
            self.snapshot_received = true;
        }
        if let Some(snapshot) =
            latest_snapshot.filter(|next| next.as_ref() != self.snapshot.as_ref())
        {
            let mut changed = self.snapshot.windows != snapshot.windows;
            if !initial_snapshot
                && changed
                && self.settings.window_placement_actions
                && !self.safe_mode
            {
                // Restore only explicitly saved and opted-in new windows. Do not
                // reposition existing windows on startup or on every snapshot.
                for window in snapshot
                    .windows
                    .iter()
                    .filter(|w| w.current_desktop && !w.minimized)
                    .filter(|w| {
                        !self
                            .snapshot
                            .windows
                            .iter()
                            .any(|old| old.same_native_window(w))
                    })
                    .take(8)
                {
                    if let Some(placement) = self
                        .settings
                        .app_rule(&window.exe)
                        .filter(|r| r.restore_window_on_open)
                        .and_then(|r| r.saved_window.as_ref())
                    {
                        let _ = self.apply_window_placement(window, placement);
                    }
                }
            }
            if self.settings.show_frequent_apps && self.snapshot.foreground != snapshot.foreground {
                if let Some(w) = snapshot
                    .windows
                    .iter()
                    .find(|w| w.hwnd == snapshot.foreground)
                {
                    let key = key_of(&w.exe);
                    if self.frequent_apps.contains_key(&key) || self.frequent_apps.len() < 128 {
                        let record = self.frequent_apps.entry(key).or_insert_with(|| {
                            (
                                0,
                                PinnedApp {
                                    name: display_name(&w.exe),
                                    path: w.exe.clone(),
                                    args: String::new(),
                                },
                            )
                        });
                        record.0 = record.0.saturating_add(1);
                        changed = true;
                    }
                }
            }
            if self.settings.show_recent_apps && self.snapshot.foreground != snapshot.foreground {
                if let Some(w) = snapshot
                    .windows
                    .iter()
                    .find(|w| w.hwnd == snapshot.foreground)
                {
                    let k = key_of(&w.exe);
                    if !self
                        .settings
                        .recent_apps
                        .first()
                        .is_some_and(|p| key_of(&p.path) == k)
                    {
                        self.settings.recent_apps.retain(|p| key_of(&p.path) != k);
                        self.settings.recent_apps.insert(
                            0,
                            PinnedApp {
                                name: display_name(&w.exe),
                                path: w.exe.clone(),
                                args: String::new(),
                            },
                        );
                        self.settings.recent_apps.truncate(12);
                        changed = true;
                    }
                }
            }
            self.snapshot = snapshot;
            if let Some(message) = controls::update_conflict_warning(&self.snapshot.windows) {
                self.notify(message);
            }
            if changed {
                self.rebuild();
                let live: HashSet<String> = self
                    .snapshot
                    .windows
                    .iter()
                    .map(|w| key_of(&w.exe))
                    .chain(
                        self.items
                            .iter()
                            .filter(|item| item.alive)
                            .map(|item| item.key.clone()),
                    )
                    .collect();
                self.notification_tracker.retain_apps(&live);
            }
        }
    }

    fn drain_notifications(&mut self, ctx: &Context) {
        use platform::notifications::Update;
        for _ in 0..256 {
            let Ok(event) = self.notification_rx.try_recv() else {
                break;
            };
            match event {
                Update::Flash { key, at } if self.settings.show_notification_badges => {
                    self.notification_tracker.flash(key, at);
                }
                Update::Toasts(toasts) if self.settings.show_notification_badges => {
                    self.notification_tracker.update_toasts(toasts);
                }
                Update::Access(message) => self.notify(message),
                Update::EmergencyRestore => self.control(Control::Restore, ctx),
                Update::RecoverySettings => {
                    self.settings_tab = controls::SettingsTab::Privacy;
                    self.open_panel(true);
                }
                Update::TogglePause => self.control(Control::ToggleIntegrationPause, ctx),
                Update::TrayQuit => self.control(Control::Quit, ctx),
                _ => {}
            }
        }
        if !self.settings.show_notification_badges
            || self.notification_ack_at.elapsed() < Duration::from_millis(125)
        {
            return;
        }
        self.notification_ack_at = Instant::now();
        let apps: Vec<_> = self
            .notification_model
            .iter()
            .filter(|item| matches!(item.kind, ItemKind::App | ItemKind::Recent))
            .map(|item| platform::notifications::AppIdentity {
                key: item.key.as_str(),
                name: item.name.as_str(),
                app_ids: item
                    .windows
                    .iter()
                    .filter_map(|w| w.app_id.as_deref())
                    .collect(),
                running: !item.windows.is_empty(),
            })
            .collect();
        // Clear only when Windows confirms foreground activation (not merely
        // on a click that may open a picker or fail to launch the application).
        let foreground = appearance::foreground_window();
        if let Some(window) = self
            .snapshot
            .windows
            .iter()
            .find(|w| Some(w.hwnd) == foreground)
        {
            let key = key_of(&window.exe);
            self.notification_tracker
                .acknowledge(&key, window.app_id.as_deref(), &apps);
        }
    }

    fn notification_badges(&self) -> HashMap<String, platform::notifications::Badge> {
        if self.presentation
            || !self.settings.show_notification_badges
            || self.settings.do_not_disturb
        {
            return HashMap::new();
        }
        let apps: Vec<_> = self
            .notification_model
            .iter()
            .filter(|item| matches!(item.kind, ItemKind::App | ItemKind::Recent))
            .map(|item| platform::notifications::AppIdentity {
                key: item.key.as_str(),
                name: item.name.as_str(),
                app_ids: item
                    .windows
                    .iter()
                    .filter_map(|w| w.app_id.as_deref())
                    .collect(),
                running: !item.windows.is_empty(),
            })
            .collect();
        let mut badges = self.notification_tracker.badges(&apps);
        badges.retain(|key, _| !self.settings.muted_apps.contains(key));
        badges
    }

    // A stable display name survives display ordering changes. If unplugged,
    // temporarily use the primary display and restore the preference on reconnect.
    fn refresh_monitor_selection(&mut self) {
        let next = platform::monitors::list();
        let topology_changed = next.len() != self.monitors.len()
            || next
                .iter()
                .zip(&self.monitors)
                .any(|(a, b)| !a.same_topology(b));
        let old_selected = self.monitors.get(self.settings.monitor).map(|m| m.handle);
        let geometry_changed = topology_changed
            || next
                .iter()
                .zip(&self.monitors)
                .any(|(a, b)| a.work != b.work);
        self.monitors = next;
        if !self.monitors.is_empty() {
            if self.settings.monitor_device.is_empty() {
                self.settings.monitor = self.settings.monitor.min(self.monitors.len() - 1);
                self.settings.monitor_device = self.monitors[self.settings.monitor].identity();
            } else if let Some(index) = self
                .monitors
                .iter()
                .position(|m| m.matches_device(&self.settings.monitor_device))
            {
                self.settings.monitor = index;
                let identity = self.monitors[index].identity();
                if self.settings.monitor_device != identity {
                    let old =
                        std::mem::replace(&mut self.settings.monitor_device, identity.clone());
                    for profile in &mut self.settings.display_profiles {
                        if profile.device.eq_ignore_ascii_case(&old) {
                            profile.device = identity.clone();
                        }
                    }
                    if !self.safe_mode && self.save_at.is_none() {
                        self.save_at = Some(Instant::now());
                    }
                }
            } else {
                // Keep the disconnected preference; display 1 is temporary.
                self.settings.monitor = 0;
            }
        }
        if geometry_changed {
            self.previews.dismiss();
            self.secondary_panel = None;
            self.popup_x = None;
            self.panel_offset = Vec2::ZERO;
            self.popup_dock = None;
            self.last_hit.clear();
        }
        if topology_changed
            || self.monitors.get(self.settings.monitor).map(|m| m.handle) != old_selected
        {
            self.secondary_docks.clear();
            self.gaming_checked = Instant::now()
                .checked_sub(Duration::from_secs(1))
                .unwrap_or_else(Instant::now);
            self.brightness = None;
            if !self.monitors.is_empty() {
                let _ = self
                    .brightness_tx
                    .try_send(BrightnessCmd::Refresh(self.settings.monitor));
            }
            platform::winwatch::refresh();
            self.rebuild();
        }
        self.seed_extra_profiles();
    }

    fn seed_extra_profiles(&mut self) {
        if self.safe_mode || !self.settings.remember_display_positions {
            return;
        }
        let displays = secondary_docks::selected_monitors(
            &self.monitors,
            self.settings.monitor,
            self.settings.dock_display_count,
        );
        let mut changed = false;
        for (slot, monitor) in displays.iter().enumerate() {
            let device = monitor.identity();
            if !self
                .settings
                .extra_display_profiles
                .iter()
                .any(|p| p.device.eq_ignore_ascii_case(&device))
            {
                let placement = self.settings.extra_placement(&device, slot);
                self.settings.set_extra_placement(&device, slot, placement);
                changed = true;
            }
        }
        if changed && self.save_at.is_none() {
            self.save_at = Some(Instant::now());
        }
    }

    fn remember_profile(settings: &mut Settings) {
        if !settings.remember_display_positions || settings.monitor_device.is_empty() {
            return;
        }
        settings
            .display_profiles
            .retain(|p| p.device != settings.monitor_device);
        settings.display_profiles.insert(
            0,
            crate::settings::DisplayProfile {
                device: settings.monitor_device.clone(),
                edge: settings.dock_edge,
                x: settings.dock_x,
                y: settings.dock_y,
            },
        );
        settings.display_profiles.truncate(32);
    }
    fn restore_profile(settings: &mut Settings) {
        if !settings.remember_display_positions {
            return;
        }
        if let Some(p) = settings
            .display_profiles
            .iter()
            .find(|p| p.device == settings.monitor_device)
        {
            settings.dock_edge = settings.allowed_dock_edge(p.edge);
            settings.dock_x = p.x.clamp(0., 1.);
            settings.dock_y = if settings.dock_edge != p.edge {
                1.0
            } else {
                p.y.clamp(0., 1.)
            };
        }
    }
    fn select_monitor(&mut self, index: usize) {
        if let Some(m) = self.monitors.get(index) {
            let name = m.identity();
            if index != self.settings.monitor || name != self.settings.monitor_device {
                Self::remember_profile(&mut self.settings);
                self.settings.monitor = index;
                self.settings.monitor_device = name;
                if self.dock_drag.is_none() {
                    Self::restore_profile(&mut self.settings);
                }
                self.brightness = None;
                let _ = self.brightness_tx.try_send(BrightnessCmd::Refresh(index));
                self.rebuild();
            }
        }
    }

    fn release_work_area(&mut self) {
        platform::appbar::unregister();
        self.appbar_height = -1;
        self.appbar_edge = None;
        self.appbar_monitor = None;
        self.appbar_retry_at = None;
        // Query synchronously AFTER ABM_REMOVE, not from the stale 2s cache.
        self.refresh_monitor_selection();
    }

    fn sync_work_area(&mut self) {
        let Some(m) = self.monitors.get(self.settings.monitor).copied() else {
            if self.appbar_height >= 0 {
                self.release_work_area();
            }
            return;
        };
        if !self.settings.avoid_window_overlap
            || self.settings.intelligent_hide
            || self.replacement_pending
            || self.startup_restore_pending
            || self.dock_drag.is_some()
        {
            if self.appbar_height >= 0 || self.appbar_retry_at.is_some() {
                self.release_work_area();
            }
            return;
        }
        let edge = self.settings.dock_edge;
        let monitor = (m.full.left, m.full.top, m.full.right, m.full.bottom);
        // Target-monitor DPI, not the scale of the previously occupied window.
        // dock_rect has a 6pt outer margin; reserve only that + the actual dock.
        let thickness =
            ((self.panel_h() + self.settings.dock_margin + 2.0) * m.scale()).ceil() as i32;
        let handoff = self.appbar_monitor != Some(monitor) || self.appbar_edge != Some(edge);
        let changed = handoff
            || self.appbar_height != thickness
            || platform::appbar::reserved_rect().is_none();
        if !changed {
            return;
        }
        if !handoff
            && self.appbar_height >= 0
            && platform::appbar::reserved_rect().is_some()
            && self
                .save_at
                .is_some_and(|at| at.elapsed() < Duration::from_millis(120))
        {
            return;
        }
        if self
            .appbar_retry_at
            .is_some_and(|when| Instant::now() < when)
        {
            return;
        }
        if platform::taskbar::shell_handle().is_none() {
            return;
        }
        if handoff {
            // One registered host at any time; never leave an old appbar behind.
            platform::appbar::unregister();
            self.appbar_height = -1;
            self.appbar_edge = None;
            self.appbar_monitor = None;
        }
        if platform::appbar::register(m.full)
            && platform::appbar::reserve_edge(m.full, thickness, edge)
        {
            self.appbar_height = thickness;
            self.appbar_monitor = Some(monitor);
            self.appbar_edge = Some(edge);
            if self.appbar_retry_at.take().is_some() {
                self.notify("Success · Windows work area reserved".into());
            }
        } else {
            platform::appbar::unregister();
            self.appbar_height = -1;
            self.appbar_monitor = None;
            self.appbar_edge = None;
            if self.appbar_retry_at.is_none() {
                self.notify("Failed · Windows could not reserve dock space; retrying.".into());
            }
            self.appbar_retry_at = Some(Instant::now() + Duration::from_secs(3));
        }
        // Windows updates each monitor's work area independently; immediately
        // refresh after both the removal and registration before laying out.
        self.refresh_monitor_selection();
    }

    fn move_dock_from_cursor(&mut self, pt: Pos2, lay: &DockLayout, ppp: f32, finish: bool) {
        if self.settings.lock_dock_layout {
            self.dock_drag = None;
            return;
        }
        let (px, py) = appearance::cursor_position().unwrap_or((
            self.last_place.0 + (pt.x * ppp).round() as i32,
            self.last_place.1 + (pt.y * ppp).round() as i32,
        ));
        if let Some(target) =
            platform::monitors::Mon::at_point(windows::Win32::Foundation::POINT { x: px, y: py })
        {
            if let Some(index) = self.monitors.iter().position(|m| m.handle == target.handle) {
                self.select_monitor(index);
            } else {
                self.refresh_monitor_selection();
                if let Some(index) = self.monitors.iter().position(|m| m.handle == target.handle) {
                    self.select_monitor(index);
                }
            }
            let full = target.full;
            // Coordinates relative to this monitor, in its own logical units.
            // The physical drag offset survives crossing a mixed-DPI boundary.
            let scale = target.scale().max(0.1);
            let screen = Rect::from_min_size(
                Pos2::ZERO,
                vec2(
                    (full.right - full.left) as f32 / scale,
                    (full.bottom - full.top) as f32 / scale,
                ),
            );
            let cursor = pos2(
                (px - full.left) as f32 / scale,
                (py - full.top) as f32 / scale,
            );
            let offset = self.dock_drag.unwrap_or(Vec2::ZERO) / scale;
            let mut size = lay.panel.size();
            if finish {
                let next_edge = self
                    .settings
                    .allowed_dock_edge(crate::geometry::nearest_edge(screen, cursor));
                if next_edge.vertical() != self.settings.dock_edge.vertical() {
                    size = vec2(size.y, size.x);
                }
                let (x, y) = crate::geometry::position_for_center(screen, size, cursor - offset);
                self.settings.dock_edge = next_edge;
                (self.settings.dock_x, self.settings.dock_y) =
                    next_edge.anchor(if next_edge.vertical() { y } else { x });
            } else {
                (self.settings.dock_x, self.settings.dock_y) =
                    crate::geometry::position_for_center(screen, size, cursor - offset);
            }
        }
        if finish {
            self.dock_drag = None;
            Self::remember_profile(&mut self.settings);
            self.appbar_retry_at = None;
            self.sync_work_area();
            self.save_preferences();
        }
    }

    // ----- geometry -----
    fn status_content_w(&self) -> f32 {
        if self.settings.top_bar_enabled {
            return 34.0;
        }
        if self.settings.dock_edge.vertical() {
            return if self.settings.show_clock { 83.0 } else { 50.0 };
        }
        if self.settings.show_clock {
            if self.settings.clock_24h {
                185.0
            } else {
                195.0
            }
        } else {
            106.0
        }
    }
    fn status_w(&self) -> f32 {
        self.status_content_w()
            + if self.settings.dedicated_tray {
                30.0
            } else {
                0.0
            }
    }
    /// One slot for every built-in control, exactly like an application icon.
    fn pitch(&self) -> f32 {
        self.slot_size() + self.settings.icon_spacing
    }
    fn widgets_w(&self) -> f32 {
        if self.settings.show_widgets && self.native_widgets {
            self.pitch()
        } else {
            0.0
        }
    }
    fn fixed_width(&self) -> f32 {
        PAD * 2.0 + self.pitch() + self.widgets_w() + self.pitch() + 14.0 + self.status_w()
    }
    fn media_w(&self) -> f32 {
        if self.presentation
            || !self.settings.show_media
            || self.media.is_none()
            || self.media_on_topbar_active()
        {
            return 0.0;
        }
        if self.settings.dock_edge.vertical() {
            return if self.panel_h() >= 54.0 { 52.0 } else { 0.0 };
        }
        let height = self.panel_h() - 12.0;
        let measured = if height >= 36.0 {
            self.media_text_widths
                .dock_title
                .max(self.media_text_widths.dock_artist)
        } else {
            self.media_text_widths.dock_title
        };
        let room = controls::media_room_for_icons(
            self.max_width - self.fixed_width(),
            self.slot_size() + self.settings.icon_spacing,
            self.items.len(),
        );
        controls::media_slot_width(room, measured, height)
    }
    fn capacity(&self) -> usize {
        let available = self.max_width - self.fixed_width() - self.media_w();
        (available / (self.slot_size() + self.settings.icon_spacing))
            .floor()
            .max(1.0) as usize
    }
    fn visible_range(&self) -> std::ops::Range<usize> {
        let cap = self.capacity();
        let start = self.item_offset.min(self.items.len().saturating_sub(cap));
        start..(start + cap).min(self.items.len())
    }
    fn slot_size(&self) -> f32 {
        self.settings.icon_size
    }
    fn base(&self) -> f32 {
        self.settings.icon_size
    }
    fn quiet_now(&self) -> bool {
        self.app_quiet
            || self.presentation
            || self.settings.do_not_disturb
            || self.settings.focus_profile != 0
            || (self.settings.quiet_fullscreen && self.fullscreen_active)
    }

    fn animation_interval(&self) -> Duration {
        let hz = |m: &platform::monitors::Mon| {
            if m.refresh_hz > 1 {
                m.refresh_hz
            } else {
                crate::settings::UNKNOWN_REFRESH_HZ
            }
        };
        let first = self
            .monitors
            .get(self.settings.monitor)
            .map(hz)
            .unwrap_or(crate::settings::UNKNOWN_REFRESH_HZ);
        let ceiling = self
            .monitors
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != self.settings.monitor)
            .take(usize::from(
                self.settings.dock_display_count.saturating_sub(1),
            ))
            .fold(first, |limit, (_, m)| limit.min(hz(m)));
        let constrained = self.settings.performance_profile.constrained()
            || self.activity.user_idle
            || self.environment.remote
            || self.presentation
            || (self.settings.battery_saver_mode && self.power.battery_saver)
            || (self.settings.adaptive_effects
                && (self.settings.low_resource_mode
                    || self.gaming_active
                    || self.power.battery_saver
                    || (self.power.ac_known
                        && !self.power.ac_online
                        && self.settings.battery_saver_mode)));
        let configured = self.settings.frame_rate_limit;
        let profile_limit = match self.settings.performance_profile {
            crate::performance::Profile::Balanced => {
                if configured == 0 {
                    60
                } else {
                    configured.min(60)
                }
            }
            crate::performance::Profile::Lightweight
            | crate::performance::Profile::BatterySaver => {
                if configured == 0 {
                    30
                } else {
                    configured.min(30)
                }
            }
            _ => configured,
        };
        crate::dock_features::frame_budget(ceiling, profile_limit, constrained)
    }

    /// Hidden and no longer sliding out, so nothing needs to be drawn.
    fn concealed(&self) -> bool {
        self.visibility.hidden && self.slide.v > 0.98
    }

    fn motion_reduced(&self) -> bool {
        self.app_quiet
            || self.settings.reduced_motion
            || self.settings.performance_profile.constrained()
            || self.activity.user_idle
            || self.presentation
            || self.environment.remote
            || (self.settings.follow_windows_motion && self.environment.reduced_motion)
    }
    fn animation_enabled(&self) -> bool {
        self.settings.animations
            && !self.gaming_active
            && !self.visibility.hidden
            && !self.settings.low_resource_mode
            && !self.motion_reduced()
            && !(self.settings.battery_saver_mode && self.power.battery_saver)
    }
    fn magnification(&self) -> f32 {
        if self.settings.animations
            && !self.gaming_active
            && !self.settings.low_resource_mode
            && !self.motion_reduced()
            && !(self.settings.battery_saver_mode && self.power.battery_saver)
        {
            self.items
                .iter()
                .filter_map(|it| it.custom_magnification)
                .fold(self.settings.magnification, f32::max)
        } else {
            1.0
        }
    }
    fn head(&self) -> f32 {
        self.base() * (self.magnification() - 1.0)
            + 42.0
            + (self.base() + 9.0 - self.panel_h()).max(0.0)
    }
    fn panel_h(&self) -> f32 {
        self.settings
            .dock_size
            .max(self.settings.minimum_dock_height())
            .max(if self.settings.dock_edge.vertical() {
                64.0
            } else {
                0.0
            })
    }
    fn panel_w(&self) -> f32 {
        let base = self.slot_size();
        let slots: f32 = self
            .visible_range()
            .map(|n| (base + self.settings.icon_spacing) * self.items[n].presence.v.clamp(0.0, 1.0))
            .sum();
        (self.fixed_width() + self.media_w() + slots).min(self.max_width)
    }
    fn envelope_width(&self) -> f32 {
        let count = self.items.len().saturating_add(1).max(1);
        let bucket = count.div_ceil(4).saturating_mul(4) as f32;
        (PAD * 2.
            + self.pitch() * 2.0
            + self.widgets_w()
            + self.media_w()
            + bucket * (80. + self.settings.icon_spacing)
            + 200.
            + 14.
            + self.status_w())
        .min(self.max_width)
    }
    fn show_popup_media(&self) -> bool {
        self.settings.cc_always_media
            || !self.settings.show_media
            || (self.media.is_some() && self.media_w() == 0.0)
    }
    fn edge_position(&self) -> (f32, f32) {
        if self.dock_drag.is_some() {
            return (self.settings.dock_x, self.settings.dock_y);
        }
        let along = if self.settings.dock_edge.vertical() {
            self.settings.dock_y
        } else {
            self.settings.dock_x
        };
        self.settings.dock_edge.anchor(along)
    }
    fn flyout_h(&self) -> f32 {
        match self.page {
            Page::Quick => controls::quick_panel_height(
                controls::QUICK_WIDTH,
                &self.settings,
                self.show_popup_media(),
            ),
            Page::Preferences => controls::SETTINGS_HEIGHT,
            Page::Launcher => controls::LAUNCHER_HEIGHT,
            Page::Notifications => controls::notification_height(
                self.frame_badges.len(),
                controls::notification_group_count(&self.badge_history),
                self.settings.update_notifications
                    && !self.safe_mode
                    && controls::update_notification_visible(Some(&self.update)),
                controls::has_conflict_warning(),
                self.settings.do_not_disturb,
            ),
            _ => controls::DETAIL_HEIGHT,
        }
    }

    fn dock_panel(&self, screen: Rect) -> Rect {
        let edge = self.settings.dock_edge;
        let axis = if edge.vertical() {
            screen.height()
        } else {
            screen.width()
        };
        let width = self.panel_w().min((axis - 4.0).max(1.0));
        let size = if edge.vertical() {
            vec2(self.panel_h(), width)
        } else {
            vec2(width, self.panel_h())
        };
        let (x, y) = self.edge_position();
        if self.dock_drag.is_some() {
            crate::geometry::dock_rect(screen, size, x, y)
        } else {
            crate::geometry::dock_rect_margin(screen, size, x, y, edge, self.settings.dock_margin)
        }
    }

    fn layout(&self, screen: Rect, hover: f32, mx: f32) -> DockLayout {
        let real_screen = screen;
        let edge = self.settings.dock_edge;
        let vertical = edge.vertical();
        let base = self.base();
        let m = self.magnification();
        let slot_size = self.slot_size();
        let panel = self.dock_panel(real_screen);
        let panel = if vertical {
            crate::geometry::transpose_rect(panel)
        } else {
            panel
        };
        let status_w = self.status_w();
        // The resting dock decides where every slot belongs. Magnification then
        // opens space around the pointer, so the icon under it never drifts.
        let pitch = self.pitch();
        let builtin_count = if self.widgets_w() > 0.0 { 3 } else { 2 };
        let range = self.visible_range();
        let sigma = pitch * self.settings.magnification_radius;
        let slot_total: f32 = range
            .clone()
            .map(|i| {
                (slot_size + self.settings.icon_spacing) * self.items[i].presence.v.clamp(0.0, 1.0)
            })
            .sum();
        let bounds_left = panel.left() + PAD + pitch * builtin_count as f32;
        let rest_status_left = panel.right() - PAD - status_w;
        let media_right = rest_status_left - 9.0;
        let wanted = self.media_w();
        // The physical panel may be clamped (for example while changing
        // displays). Recheck against the actual icon bounds before painting.
        let actual_room = (media_right - bounds_left - slot_total).max(0.0);
        let media_width = if vertical {
            if wanted > 0.0 && actual_room >= wanted {
                wanted
            } else {
                0.0
            }
        } else {
            let height = panel.height() - 12.0;
            let text = if height >= 36.0 {
                self.media_text_widths
                    .dock_title
                    .max(self.media_text_widths.dock_artist)
            } else {
                self.media_text_widths.dock_title
            };
            controls::media_slot_width(wanted.min(actual_room), text, height)
        };
        let bounds_right = media_right - media_width;
        let midpoint = (bounds_left + bounds_right) / 2.0;
        // (resting left edge, slot width, resting icon size, added size)
        let mut slots: Vec<(f32, f32, f32, f32)> = Vec::new();
        let mut push = |x: f32, presence: f32, custom: Option<f32>| {
            let slot = pitch * presence;
            let configured = if m > 1.0 {
                custom.unwrap_or(self.settings.magnification)
            } else {
                1.0
            };
            let strength = (configured - 1.0) * hover.clamp(0.0, 1.0);
            let scale = if strength > 0.0001 {
                crate::dock_features::magnification_curve(
                    mx - (x + slot / 2.0),
                    sigma,
                    strength,
                    self.settings.magnification_curve,
                )
            } else {
                1.0
            };
            slots.push((x, slot, base * presence, base * (scale - 1.0) * presence));
            x + slot
        };
        let mut x = panel.left() + PAD;
        for _ in 0..builtin_count {
            x = push(x, 1.0, None);
        }
        let mut x = midpoint - slot_total / 2.0;
        for i in range.clone() {
            x = push(
                x,
                self.items[i].presence.v.clamp(0.0, 1.0),
                self.items[i].custom_magnification,
            );
        }
        let axis = if vertical {
            real_screen.y_range()
        } else {
            real_screen.x_range()
        };
        let wanted_extra: f32 = slots.iter().map(|s| s.3).sum();
        let room = (axis.span() - 4.0 - panel.width()).max(0.0);
        let fit = if wanted_extra > 0.0 {
            (room / wanted_extra).min(1.0)
        } else {
            0.0
        };
        let extra = wanted_extra * fit;
        let before: f32 = slots
            .iter()
            .map(|(x, slot, _, added)| added * fit * ((mx - x) / slot.max(0.01)).clamp(0.0, 1.0))
            .sum();
        let left = (panel.left() - before)
            .min(axis.max - 2.0 - panel.width() - extra)
            .max(axis.min + 2.0)
            .min(panel.left());
        let mut shift = left - panel.left();
        let panel = Rect::from_min_max(
            pos2(left, panel.top()),
            pos2(panel.right() + shift + extra, panel.bottom()),
        );
        let placed: Vec<(f32, f32)> = slots
            .iter()
            .map(|(x, slot, size, added)| {
                let added = added * fit;
                let center = x + shift + (slot + added) / 2.0;
                shift += added;
                (center, size + added)
            })
            .collect();
        let icon = |(x, size): (f32, f32), bounce: f32| {
            Rect::from_center_size(
                pos2(x, panel.bottom() - 9.0 - size / 2.0 + bounce),
                Vec2::splat(size),
            )
        };
        let start = icon(placed[0], 0.0);
        let widgets = if builtin_count == 3 {
            icon(placed[1], 0.0)
        } else {
            Rect::NOTHING
        };
        let settings_app = icon(placed[builtin_count - 1], 0.0);
        let status = Rect::from_min_max(
            pos2(panel.right() - PAD - status_w, panel.top() + 6.0),
            pos2(panel.right() - PAD, panel.bottom() - 6.0),
        );
        let media = if media_width > 0.0 {
            let right = status.left() - 9.0;
            Rect::from_min_max(
                pos2(right - media_width + 8.0, panel.top() + 6.0),
                pos2(right, panel.bottom() - 6.0),
            )
        } else {
            Rect::NOTHING
        };
        let mut items: Vec<ItemLayout> = (0..self.items.len())
            .map(|_| ItemLayout {
                rect: Rect::NOTHING,
            })
            .collect();
        for (i, slot) in range.zip(&placed[builtin_count..]) {
            items[i] = ItemLayout {
                rect: icon(*slot, self.bounce_offset(&self.items[i])),
            };
        }
        let mirror = |r: Rect| {
            if matches!(edge, DockEdge::Top | DockEdge::Left) && r.is_positive() {
                Rect::from_min_max(
                    pos2(r.left(), 2.0 * panel.center().y - r.bottom()),
                    pos2(r.right(), 2.0 * panel.center().y - r.top()),
                )
            } else {
                r
            }
        };
        let real = |r: Rect| {
            if vertical && r.is_positive() {
                crate::geometry::transpose_rect(r)
            } else {
                r
            }
        };
        for item in &mut items {
            item.rect = real(mirror(item.rect));
        }
        DockLayout {
            screen: real_screen,
            panel: real(panel),
            items,
            status: real(status),
            divider_x: status.left() - 5.0,
            start: real(mirror(start)),
            settings_app: real(mirror(settings_app)),
            widgets: real(mirror(widgets)),
            media: real(media),
        }
    }

    fn bounce_offset(&self, it: &AnimItem) -> f32 {
        if !self.animation_enabled() || !self.settings.animation_profile.expressive() {
            return 0.0;
        }
        if self.settings.minimize_feedback {
            if let Some(at) = self.minimizing.get(&it.key) {
                let t = at.elapsed().as_secs_f32() / 0.35;
                if t < 1. {
                    return -self.settings.icon_size * 0.12 * (std::f32::consts::PI * t).sin();
                }
            }
        }
        if !self.settings.launch_bounce {
            return 0.0;
        }
        match self.launching.get(&it.key) {
            Some(t0) => {
                let t = t0.elapsed().as_secs_f32();
                if t > 1.15 {
                    0.0
                } else {
                    -self.settings.icon_size
                        * 0.42
                        * (std::f32::consts::PI * t / 0.62).sin().abs()
                        * (1.0 - t / 1.15)
                }
            }
            None => 0.0,
        }
    }

    /// The dock follows the theme: white glass in light mode, dark otherwise.
    fn dock_light(&self) -> bool {
        self.light
    }

    fn glass_fill(&self, opacity: u8, glass: bool, native: bool, overlap: bool) -> Color32 {
        let base = if glass {
            crate::dock_features::glass_base(self.light)
        } else if self.light {
            [242, 242, 242]
        } else {
            [32, 32, 32]
        };
        let mut rgb = if self.settings.custom_tint {
            self.settings.tint
        } else if self.settings.dock_style == DockStyle::Retro {
            [106, 116, 127]
        } else {
            base
        };
        if glass && self.settings.system_accent_glass && !self.settings.custom_tint {
            if let Some(accent) = self.glass_color {
                for i in 0..3 {
                    rgb[i] = (f32::from(base[i]) * 0.78 + f32::from(accent[i]) * 0.22) as u8;
                }
            }
        }
        let mut alpha = if glass {
            crate::dock_features::glass_alpha(opacity, self.settings.glass_transparency, native)
        } else {
            f32::from(opacity) * 2.55
        };
        // Real blur already softens the window behind it, so the glass stays clear.
        if glass && !native && self.settings.dynamic_transparency && overlap {
            alpha = (alpha + 30.0).min(255.0);
        }
        // Scaling the colour blends like the design does; mixing in linear light
        // (`from_rgba_unmultiplied`) comes out paler.
        Color32::from_rgb(rgb[0], rgb[1], rgb[2])
            .gamma_multiply(alpha.round().clamp(0.0, 255.0) / 255.0)
    }

    // ----- painting -----
    fn draw(&mut self, ui: &mut Ui, lay: &DockLayout, actions: &mut Vec<Action>) {
        let ctx = ui.ctx().clone();
        let p = ui.painter().clone();
        let light = self.dock_light();
        let fill = self.glass_fill(
            self.settings.opacity,
            self.settings.effective_glass(),
            // The launcher's own glass is behind the dock while it is open.
            self.dock_acrylic.active()
                || (self.quick_open && self.page == Page::Launcher && self.quick_acrylic.active()),
            self.glass_overlap,
        );
        let alpha = fill.a();
        let (border, fg) = if light {
            (Color32::from_black_alpha(34), Color32::from_gray(30))
        } else {
            (Color32::WHITE.gamma_multiply(0.25), Color32::WHITE)
        };
        let tooltip_was_visible = self.tooltip_rect.is_some();
        if !tooltip_was_visible {
            self.tooltip_fade_at = Instant::now();
        }
        self.tooltip_rect = None;
        let radius =
            crate::geometry::dock_corner_radius(lay.panel, self.settings.effective_roundness());
        // Two inexpensive shadow layers (the native region clips the rest).
        if self.settings.dock_shadow > 0 {
            let strength = f32::from(self.settings.dock_shadow) / 100.0;
            // Match the small native region around the dock rather than a
            // full-monitor transparent input surface.
            // Rings, not filled shapes: those also darkened the glass itself.
            for i in 0..3 {
                let e = (i as f32 + 0.5) * 1.3;
                p.rect_stroke(
                    lay.panel.expand(e),
                    Rounding::same(radius + e),
                    Stroke::new(
                        1.3_f32,
                        Color32::from_black_alpha((22.0 * strength * (3 - i) as f32) as u8),
                    ),
                );
            }
        }
        p.rect_filled(lay.panel, Rounding::same(radius), fill);
        if !self.settings.effective_glass() {
            p.rect_stroke(
                lay.panel,
                Rounding::same(radius),
                Stroke::new(1.0_f32, border),
            );
        }

        let vertical = self.settings.dock_edge.vertical();
        let classic = self.settings.dock_style == DockStyle::Classic
            && self.settings.dock_edge == DockEdge::Bottom;
        if classic {
            let r = lay.panel;
            let y = r.bottom() - r.height() * 0.46;
            let inset = (r.width() * 0.08).min(24.0);
            let shelf = vec![
                pos2(r.left() + inset, y),
                pos2(r.right() - inset, y),
                pos2(r.right() - 2.0, r.bottom() - 5.0),
                pos2(r.left() + 2.0, r.bottom() - 5.0),
            ];
            p.add(Shape::convex_polygon(
                shelf,
                Color32::from_rgba_unmultiplied(175, 185, 198, alpha),
                Stroke::new(1.0_f32, Color32::from_white_alpha(150)),
            ));
            p.line_segment(
                [
                    pos2(r.left() + 4.0, r.bottom() - 4.0),
                    pos2(r.right() - 4.0, r.bottom() - 4.0),
                ],
                Stroke::new(3.0_f32, Color32::from_gray(75)),
            );
        }
        // Restrained edge lighting gives the floating dock a finished surface
        // without additional effects, blur allocations or layout changes.
        if !classic && !self.settings.effective_glass() {
            let inner = lay.panel.shrink(1.0);
            if inner.is_positive() {
                p.rect_stroke(
                    inner,
                    Rounding::same((radius - 1.0).max(0.0)),
                    Stroke::new(
                        0.65_f32,
                        Color32::from_white_alpha(if light { 140 } else { 18 }),
                    ),
                );
            }
        }
        if self.settings.effective_glass() {
            controls::glass_surface(
                &p,
                lay.panel,
                radius,
                light,
                self.settings.glass_highlights,
                self.settings.glass_depth,
                vertical,
            );
            if self.settings.directional_glass && self.animation_enabled() {
                if let Some(pointer) = ctx.input(|i| i.pointer.hover_pos()) {
                    controls::glass_pointer_light(&p, lay.panel, radius, vertical, pointer);
                }
            }
        }

        // Drag the dock by its top edge or empty glass. Application icons
        // retain their own click/drag handling.
        let bg = ui.interact(lay.panel, Id::new("dock_bg"), Sense::click_and_drag());
        let media_press = ui.input(|i| {
            i.pointer
                .press_origin()
                .is_some_and(|pt| lay.media.contains(pt))
        });
        // The media strip has its own interaction semantics. Only a drag
        // started outside it can reposition the dock itself.
        if (bg.drag_started() && !media_press)
            || (self.dock_drag.is_some() && (bg.dragged() || bg.drag_stopped()))
        {
            if let Some(pt) = ui.input(|i| i.pointer.interact_pos()) {
                actions.push(Action::MoveDock(pt, bg.drag_started(), bg.drag_stopped()));
            }
        }
        if bg.secondary_clicked()
            && !ui.input(|i| {
                i.pointer
                    .interact_pos()
                    .is_some_and(|pt| lay.media.contains(pt))
            })
        {
            actions.push(Action::ContextDock);
        }

        let pointer = ctx.input(|i| i.pointer.hover_pos());
        let badges = &self.frame_badges;
        let mut tooltip: Option<(Rect, String)> = None;
        for (i, (it, l)) in self.items.iter().zip(&lay.items).enumerate() {
            if l.rect.width() < 2.0 {
                continue;
            }
            let alpha = it.presence.v.clamp(0.0, 1.0);
            let dragging_me = self.dragging.as_deref() == Some(&it.key);
            let mut rect = l.rect;
            if self.animation_enabled() && self.settings.smooth_icon_positions && !dragging_me {
                let id = Id::new(("dock-icon-position", &it.key));
                rect = self.glide_icon(&ctx, id, rect);
                let active = it
                    .windows
                    .iter()
                    .any(|w| w.hwnd == self.snapshot.foreground);
                let focus = if self.settings.smooth_app_focus && self.settings.focus_indicator {
                    controls::paced_fraction(
                        &ctx,
                        id.with("focus"),
                        active,
                        true,
                        self.animation_interval(),
                    )
                } else {
                    0.0
                };
                if self.settings.animation_profile.expressive() && self.settings.smooth_app_focus {
                    // A brief pulse; the icon returns to the common size.
                    let pulse = (std::f32::consts::PI * focus).sin().max(0.0);
                    rect =
                        Rect::from_center_size(rect.center(), rect.size() * (1.0 + 0.05 * pulse));
                }
            } else {
                ctx.data_mut(|d| {
                    d.insert_temp(Id::new(("dock-icon-position", &it.key)), rect.center())
                });
            }
            if dragging_me {
                if let Some(pt) = pointer {
                    rect = Rect::from_center_size(pt, rect.size());
                }
            }
            let previous = i
                .checked_sub(1)
                .filter(|&index| lay.items[index].rect.is_positive());
            if self.settings.show_separators
                && (it.separator_before
                    || (self.settings.smart_separators
                        && previous.is_some_and(|index| {
                            self.items[index].kind != it.kind
                                || self.items[index].pinned != it.pinned
                        })))
            {
                let prev = previous
                    .map(|index| lay.items[index].rect.center())
                    .unwrap_or(lay.settings_app.center());
                let c = (prev.to_vec2() + rect.center().to_vec2()) * 0.5;
                let c = Pos2::ZERO + c;
                let d = if vertical {
                    vec2(lay.panel.width() * 0.27, 0.)
                } else {
                    vec2(0., lay.panel.height() * 0.27)
                };
                p.line_segment([c - d, c + d], Stroke::new(1.0_f32, border));
            }
            if self.settings.notification_wiggle
                && self.animation_enabled()
                && self.settings.animation_profile.expressive()
                && !dragging_me
            {
                if let Some(at) = badges.get(&it.key).and_then(|b| b.pulse) {
                    let t = at.elapsed().as_secs_f32();
                    if t < self.settings.notification_bounce_secs as f32 && t < 1.2 {
                        let d = (t * 23.).sin() * 4.5 * (1. - t / 1.2);
                        rect = rect.translate(match self.settings.dock_edge {
                            DockEdge::Bottom | DockEdge::Top => vec2(d, 0.),
                            DockEdge::Left | DockEdge::Right => vec2(0., d),
                        });
                        ctx.request_repaint_after(self.animation_interval());
                    }
                }
            }
            if self.settings.classic_reflections && !vertical && !dragging_me {
                if let Some(t) = self.icons.get(&it.key) {
                    let depth = rect.height() * 0.20;
                    let (reflection, uv) = if self.settings.dock_edge == DockEdge::Bottom {
                        (
                            Rect::from_min_max(
                                pos2(rect.left(), rect.bottom()),
                                pos2(
                                    rect.right(),
                                    (rect.bottom() + depth).min(lay.panel.bottom() - 2.0),
                                ),
                            ),
                            Rect::from_min_max(pos2(0.0, 1.0), pos2(1.0, 0.80)),
                        )
                    } else {
                        (
                            Rect::from_min_max(
                                pos2(rect.left(), (rect.top() - depth).max(lay.panel.top() + 2.0)),
                                pos2(rect.right(), rect.top()),
                            ),
                            Rect::from_min_max(pos2(0.0, 0.20), pos2(1.0, 0.0)),
                        )
                    };
                    if reflection.is_positive() {
                        p.image(
                            t.id(),
                            reflection,
                            uv,
                            Color32::WHITE.gamma_multiply(alpha * 0.18),
                        );
                    }
                }
            }
            if self.animation_enabled()
                && self.settings.animation_profile.expressive()
                && self.settings.minimize_feedback
            {
                if let Some(at) = self.minimizing.get(&it.key) {
                    let t = (at.elapsed().as_secs_f32() / 0.35).clamp(0.0, 1.0);
                    if t < 1.0 {
                        let eased = 1.0 - (1.0 - t).powi(3);
                        let distance = (1.0 - eased) * 30.0;
                        let offset = match self.settings.dock_edge {
                            DockEdge::Bottom => vec2(0.0, -distance),
                            DockEdge::Top => vec2(0.0, distance),
                            DockEdge::Left => vec2(distance, 0.0),
                            DockEdge::Right => vec2(-distance, 0.0),
                        };
                        let ghost = Rect::from_center_size(
                            rect.center() + offset,
                            rect.size() * (1.0 + (1.0 - eased) * 0.6),
                        );
                        p.rect_filled(ghost, 5.0, fg.gamma_multiply(0.13 * (1.0 - t)));
                        p.rect_stroke(
                            ghost,
                            5.0,
                            Stroke::new(1.0_f32, fg.gamma_multiply(0.45 * (1.0 - t))),
                        );
                    }
                }
            }
            let remove_ready = dragging_me
                && self.settings.drag_to_remove
                && pointer.is_some_and(|pt| {
                    crate::dock_features::removal_distance(lay.panel, self.settings.dock_edge, pt)
                        >= self.base() * self.settings.drag_remove_distance
                });
            if self.hover.v <= 0.001 && !dragging_me {
                rect = controls::snap_icon(&p, rect);
            }
            self.paint_icon(
                &p,
                it,
                rect,
                alpha
                    * if remove_ready {
                        0.38
                    } else if dragging_me {
                        0.85
                    } else {
                        1.0
                    },
                fg,
            );
            if remove_ready {
                let label = "Release to unpin";
                let tip = Rect::from_center_size(
                    rect.center() + vec2(0.0, -rect.height() / 2.0 - 16.0),
                    vec2(118.0, 27.0),
                );
                p.rect_filled(tip, 7.0, Color32::from_gray(40));
                p.text(
                    tip.center(),
                    Align2::CENTER_CENTER,
                    label,
                    FontId::proportional(12.0),
                    Color32::WHITE,
                );
            }
            if let Some(badge) = badges
                .get(&it.key)
                .copied()
                .filter(|b| b.visible() && !self.quiet_now())
            {
                let flashing = self.settings.notification_bounce
                    && self.animation_enabled()
                    && badge.blinking(Duration::from_secs(
                        self.settings.notification_bounce_secs as u64,
                    ));
                if flashing {
                    ctx.request_repaint_after(Duration::from_millis(170));
                    let phase = badge.pulse.map_or(0, |at| at.elapsed().as_millis() / 330);
                    if phase % 2 == 0 {
                        p.rect_filled(rect, 8.0, Color32::from_rgba_unmultiplied(220, 30, 48, 60));
                        p.rect_stroke(
                            rect.shrink(0.5),
                            8.0,
                            Stroke::new(2.0_f32, Color32::from_rgb(234, 61, 68)),
                        );
                    }
                }
                let label = badge.text();
                let badge_scale = if self.settings.badge_motion && self.animation_enabled() {
                    if let Some(at) = badge.pulse {
                        let t = (at.elapsed().as_secs_f32() / 0.20).clamp(0.0, 1.0);
                        if t < 1.0 {
                            ctx.request_repaint_after(self.animation_interval());
                        }
                        0.85 + 0.15 * crate::dock_features::ease_arrival(t)
                    } else {
                        1.0
                    }
                } else {
                    1.0
                };
                let height =
                    ((rect.height() * 0.37).clamp(13.0, 19.0) * badge_scale).min(rect.height());
                let width = (height
                    + if label.len() > 1 {
                        (label.len() - 1) as f32 * 6.0
                    } else {
                        0.0
                    })
                .min(rect.width());
                let r = Rect::from_min_size(
                    pos2(rect.right() - width, rect.top()),
                    vec2(width, height),
                );
                p.rect_filled(r, height / 2.0, Color32::from_rgb(206, 32, 50));
                p.text(
                    r.center(),
                    Align2::CENTER_CENTER,
                    label,
                    FontId::proportional((height * 0.65).min(12.0)),
                    Color32::WHITE,
                );
                if pointer.is_some_and(|pt| rect.contains(pt))
                    && self.settings.show_tooltips
                    && !self.quick_open
                {
                    let detail = if badge.count > 0 {
                        format!("{} · {} new Windows notification(s)", it.name, badge.count)
                    } else {
                        format!("{} · App requests attention", it.name)
                    };
                    tooltip = Some((l.rect, detail));
                }
            }
            if let Some(label) = crate::dock_features::window_group_label(it.windows.len())
                .filter(|_| it.alive && !dragging_me)
            {
                let height = (rect.height() * 0.32).clamp(12.0, 17.0).min(rect.height());
                let width = (height + label.len().saturating_sub(1) as f32 * 5.0).min(rect.width());
                let group = Rect::from_min_size(rect.left_top(), vec2(width, height));
                p.rect_filled(group, height / 2.0, Color32::from_gray(72));
                p.text(
                    group.center(),
                    Align2::CENTER_CENTER,
                    label,
                    FontId::proportional((height * 0.68).min(11.0)),
                    Color32::WHITE,
                );
            }
            let indicator_presence = controls::paced_fraction(
                &ctx,
                Id::new(("dock-indicator", &it.key)),
                !it.windows.is_empty()
                    && self.settings.indicator_style != crate::settings::IndicatorStyle::None,
                self.settings.indicator_motion && self.animation_enabled(),
                self.animation_interval(),
            );
            if indicator_presence > 0.0 && !dragging_me {
                let alpha = alpha * indicator_presence;
                let fg_win = self.settings.focus_indicator
                    && it
                        .windows
                        .iter()
                        .any(|w| w.hwnd == self.snapshot.foreground);
                let c = match self.settings.dock_edge {
                    DockEdge::Bottom => pos2(l.rect.center().x, lay.panel.bottom() - 4.5),
                    DockEdge::Top => pos2(l.rect.center().x, lay.panel.top() + 4.5),
                    DockEdge::Left => pos2(lay.panel.left() + 4.5, l.rect.center().y),
                    DockEdge::Right => pos2(lay.panel.right() - 4.5, l.rect.center().y),
                };
                use crate::settings::IndicatorStyle::*;
                let indicator = self.indicator_color(controls::dock_mark(light));
                if self.settings.indicator_style == None {
                    // Explicitly disabled.
                } else if self.settings.indicator_style == Glow
                    || (classic && self.settings.indicator_style == Automatic)
                {
                    let glow = indicator;
                    p.circle_filled(c, 4.0, glow.gamma_multiply(alpha * 0.25));
                    p.circle_filled(
                        c,
                        2.0,
                        glow.gamma_multiply(alpha * if fg_win { 1.0 } else { 0.65 }),
                    );
                } else if self.settings.indicator_style == Bars
                    || (fg_win && self.settings.indicator_style == Automatic)
                {
                    p.rect_filled(
                        Rect::from_center_size(
                            c,
                            if vertical {
                                vec2(3.0, 13.0)
                            } else {
                                vec2(13.0, 3.0)
                            },
                        ),
                        2.0,
                        indicator.gamma_multiply(alpha * if fg_win { 1.0 } else { 0.6 }),
                    );
                } else {
                    p.circle_filled(
                        c,
                        2.0,
                        self.indicator_color(fg).gamma_multiply(0.55 * alpha),
                    );
                }
            }
            if !it.alive {
                continue;
            }
            let r = ui.interact(
                if dragging_me { l.rect } else { rect },
                Id::new(("item", &it.key)),
                Sense::click_and_drag(),
            );
            r.widget_info(|| {
                WidgetInfo::labeled(
                    WidgetType::Button,
                    true,
                    if it.windows.len() > 1 {
                        format!("{} · {} windows", it.name, it.windows.len())
                    } else {
                        it.name.clone()
                    },
                )
            });
            if r.hovered()
                && self.dragging.is_none()
                && self.settings.show_tooltips
                && !self.quick_open
            {
                // Running apps use a native live preview, not a textual count.
                if it.windows.is_empty() && !badges.contains_key(&it.key) {
                    tooltip = Some((l.rect, it.name.clone()));
                }
            }
            if r.double_clicked() && self.settings.double_click_minimize && !it.windows.is_empty() {
                actions.push(Action::DoubleClick(i));
            } else if r.clicked() {
                if self.settings.shift_click_launch
                    && ctx.input(|i| i.modifiers.shift)
                    && matches!(it.kind, ItemKind::App | ItemKind::Recent)
                {
                    actions.push(Action::MiddleClick(i));
                } else {
                    actions.push(Action::Click(i));
                }
            }
            if r.middle_clicked() && self.settings.middle_click_launch {
                actions.push(Action::MiddleClick(i));
            }
            if r.secondary_clicked() {
                actions.push(Action::ContextItem(i));
            }
            if it.pinned {
                if r.dragged() {
                    if let Some(pt) = pointer {
                        actions.push(Action::Drag(i, pt));
                    }
                }
                if r.drag_stopped() {
                    if let Some(pt) = pointer.or(r.interact_pointer_pos()) {
                        actions.push(Action::DragEnd(i, pt));
                    }
                }
            }
        }
        let grip = match self.settings.dock_edge {
            DockEdge::Bottom => Rect::from_center_size(
                pos2(lay.panel.center().x, lay.panel.top() + 4.),
                vec2(62., 8.),
            ),
            DockEdge::Top => Rect::from_center_size(
                pos2(lay.panel.center().x, lay.panel.bottom() - 4.),
                vec2(62., 8.),
            ),
            DockEdge::Left => Rect::from_center_size(
                pos2(lay.panel.right() - 4., lay.panel.center().y),
                vec2(8., 62.),
            ),
            DockEdge::Right => Rect::from_center_size(
                pos2(lay.panel.left() + 4., lay.panel.center().y),
                vec2(8., 62.),
            ),
        };
        let grab = ui.interact(grip, Id::new("move-dock-grip"), Sense::drag());
        // The handle appears when it is useful instead of cutting across icons.
        let grip_presence = controls::paced_fraction(
            &ctx,
            Id::new("dock-grip-presence"),
            grab.hovered() || self.dock_drag.is_some(),
            self.animation_enabled(),
            self.animation_interval(),
        );
        p.rect_filled(
            Rect::from_center_size(
                grip.center(),
                if vertical {
                    vec2(2., 28.)
                } else {
                    vec2(28., 2.)
                },
            ),
            1.,
            fg.gamma_multiply(0.5 * grip_presence),
        );
        if grab.drag_started() || grab.dragged() || grab.drag_stopped() {
            if let Some(pt) = ui.input(|i| i.pointer.interact_pos()) {
                actions.push(Action::MoveDock(
                    pt,
                    grab.drag_started(),
                    grab.drag_stopped(),
                ));
            }
        }
        grab.on_hover_cursor(CursorIcon::Grab)
            .on_hover_text("Drag dock to move");

        if self.settings.resize_from_dock {
            let center = if vertical {
                pos2(lay.panel.center().x, lay.status.top() - 5.0)
            } else {
                pos2(lay.divider_x, lay.panel.center().y)
            };
            let handle = Rect::from_center_size(
                center,
                if vertical {
                    vec2(lay.panel.width() - 16.0, 10.0)
                } else {
                    vec2(10.0, lay.panel.height() - 16.0)
                },
            );
            let response = ui.interact(handle, Id::new("dock-size-divider"), Sense::drag());
            if response.hovered() || response.dragged() {
                p.rect_filled(handle.shrink(2.0), 3.0, fg.gamma_multiply(0.22));
            }
            if response.drag_started() || response.dragged() || response.drag_stopped() {
                actions.push(Action::ResizeDock(
                    response.drag_started(),
                    response.drag_stopped(),
                ));
            }
            response
                .on_hover_cursor(if vertical {
                    CursorIcon::ResizeHorizontal
                } else {
                    CursorIcon::ResizeVertical
                })
                .on_hover_text("Drag to resize the dock");
        }

        // Distinct launch button and running-app overflow controls.
        let start = ui.interact(lay.start, Id::new("start_launch"), Sense::click());
        let at_rest = self.hover.v <= 0.001;
        let (animate, interval) = (self.animation_enabled(), self.animation_interval());
        // Hovering only magnifies, as for apps. The tile marks an open panel.
        let open_tile = |rect: Rect, id: &str, on: bool| {
            let t =
                controls::paced_fraction(&ctx, Id::new(("dock-hover", id)), on, animate, interval);
            if t > 0.0 {
                p.rect_filled(
                    rect.expand(2.0),
                    rect.width() * 0.24,
                    fg.gamma_multiply(0.12 * t),
                );
            }
        };
        let place = |rect: Rect, id: &str| {
            let id = Id::new(("dock-builtin-position", id));
            let rect = if animate && self.settings.smooth_icon_positions {
                self.glide_icon(&ctx, id, rect)
            } else {
                ctx.data_mut(|d| d.insert_temp(id, rect.center()));
                rect
            };
            if at_rest {
                controls::snap_icon(&p, rect)
            } else {
                rect
            }
        };
        let start_art = place(lay.start, "start");
        open_tile(
            start_art,
            "start",
            self.quick_open && self.page == Page::Launcher,
        );
        // Theme-aware fallback logo (also the accent for the Settings indicator).
        let logo = if light {
            Color32::from_rgb(0, 104, 196)
        } else {
            Color32::from_rgb(89, 177, 249)
        };
        if let Some(texture) = &self.start_logo {
            p.image(
                texture.id(),
                start_art,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        } else {
            controls::windows_panes(&p, start_art, logo);
        }
        if start.clicked() {
            actions.push(Action::Start);
        }
        if start.secondary_clicked() {
            actions.push(Action::Launcher);
        }
        if start.hovered() && !self.quick_open && self.settings.show_tooltips {
            tooltip = Some((
                lay.start,
                "Start\nRight-click for the DesktopUI launcher".into(),
            ));
        }
        let settings = ui.interact(
            lay.settings_app,
            Id::new("built-in-settings-app"),
            Sense::click(),
        );
        let settings_art = place(lay.settings_app, "settings");
        open_tile(settings_art, "settings", self.settings_open);
        controls::settings_app_icon(&p, settings_art, light, self.settings.icon_shape);
        if self.settings_open {
            p.rect_filled(
                Rect::from_center_size(
                    match self.settings.dock_edge {
                        DockEdge::Bottom => {
                            pos2(lay.settings_app.center().x, lay.panel.bottom() - 4.5)
                        }
                        DockEdge::Top => pos2(lay.settings_app.center().x, lay.panel.top() + 4.5),
                        DockEdge::Left => pos2(lay.panel.left() + 4.5, lay.settings_app.center().y),
                        DockEdge::Right => {
                            pos2(lay.panel.right() - 4.5, lay.settings_app.center().y)
                        }
                    },
                    if vertical {
                        vec2(3., 13.)
                    } else {
                        vec2(13., 3.)
                    },
                ),
                2.,
                logo,
            );
        }
        if settings.clicked() || settings.secondary_clicked() {
            actions.push(Action::SettingsApp);
        }
        if settings.hovered() && !self.quick_open && self.settings.show_tooltips {
            tooltip = Some((lay.settings_app, "DesktopUI Settings".into()));
        }
        if lay.widgets.is_positive() {
            let r = lay.widgets;
            let response = ui.interact(r, Id::new("windows-widgets"), Sense::click());
            response
                .widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, "Windows Widgets"));
            controls::widgets_icon(&p, place(r, "widgets"), fg, 1.0);
            if response.clicked() {
                actions.push(Action::Widgets);
            }
            if response.hovered() && !self.quick_open && self.settings.show_tooltips {
                tooltip = Some((r, "Windows Widgets".into()));
            }
        }
        if let Some((r, text)) = tooltip {
            self.tooltip_rect =
                Some(self.paint_tooltip(&p, r, &text, fg, fill, border, lay.screen));
        }
        if self.items.len() > self.capacity() {
            let text = format!(
                "Showing apps {}–{} of {}. Scroll over dock for more.",
                self.visible_range().start + 1,
                self.visible_range().end,
                self.items.len()
            );
            bg.on_hover_text(text);
        }
        if lay.media.is_positive() {
            // Capture the secondary click across the entire player, including
            // its transport buttons. Do not open the dock context menu.
            if !self.safe_mode
                && ui.input(|i| {
                    i.pointer.secondary_clicked()
                        && i.pointer
                            .interact_pos()
                            .is_some_and(|pt| lay.media.contains(pt))
                })
            {
                actions.push(Action::MoveMediaToTopbar);
            }
            if let Some(media) = self.media.as_ref() {
                if let Some(action) =
                    controls::media_strip(ui, lay.media, light, media, self.media_picture())
                {
                    match action {
                        controls::MediaStripAction::OpenSource => {
                            actions.push(Action::OpenMediaSource(media.source_id.clone()));
                        }
                        controls::MediaStripAction::PictureInPicture => {
                            actions.push(Action::PictureInPicture);
                        }
                        controls::MediaStripAction::Transport(action) => {
                            actions.push(Action::Media(platform::media::Command {
                                source_id: media.source_id.clone(),
                                action,
                            }));
                        }
                    }
                }
                // Native compact hit regions clip egui's ordinary popups.
                // Paint track details using the dock's own bounded tooltip.
                if !self.quick_open
                    && self.settings.show_tooltips
                    && pointer.is_some_and(|pt| lay.media.contains(pt))
                {
                    let open_hint = if !self.safe_mode
                        && !media.source_id.is_empty()
                        && controls::media_strip_has_cover(lay.media)
                    {
                        if media.pip_browser().is_some() {
                            "\nClick icon for picture-in-picture, details to open app"
                        } else {
                            "\nClick album cover or track details to open app"
                        }
                    } else {
                        ""
                    };
                    let detail = format!(
                        "{}\n{}\n{}{}\nRight-click to move to TopBar",
                        media.title, media.artist, media.source_name, open_hint,
                    );
                    self.tooltip_rect = Some(
                        self.paint_tooltip(&p, lay.media, &detail, fg, fill, border, lay.screen),
                    );
                }
            }
        }
        p.rect_filled(lay.status, 10.0, controls::glass_tile(light));
        let mut status = lay.status;
        let mut status_tip: Option<(Rect, String)> = None;
        if self.settings.dedicated_tray {
            let tray = if vertical {
                let r = Rect::from_min_size(status.min, vec2(status.width(), 28.0));
                status.min.y += 30.0;
                r
            } else {
                let r = Rect::from_min_size(status.min, vec2(28.0, status.height()));
                status.min.x += 30.0;
                r
            };
            let hit = ui.interact(tray, Id::new("system-tray-button"), Sense::click());
            hit.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, "System tray"));
            if hit.hovered() || (self.quick_open && self.page == Page::Tray) {
                p.rect_filled(tray, 8.0, fg.gamma_multiply(0.12));
            }
            p.line_segment(
                [
                    tray.center() + vec2(-5.0, 2.0),
                    tray.center() + vec2(0.0, -3.0),
                ],
                Stroke::new(1.6_f32, fg),
            );
            p.line_segment(
                [
                    tray.center() + vec2(0.0, -3.0),
                    tray.center() + vec2(5.0, 2.0),
                ],
                Stroke::new(1.6_f32, fg),
            );
            if hit.hovered() {
                status_tip = Some((tray, "Open system tray".into()));
            }
            if hit.clicked() {
                if self.quick_open && self.page == Page::Tray {
                    actions.push(Action::Control(Control::DismissPanel));
                } else {
                    actions.push(Action::Control(Control::View(Page::Tray)));
                }
            }
        }
        let notification_count: usize = if self.settings.muted_apps.is_empty() {
            self.notification_tracker.total().0
        } else {
            badges.values().map(|b| b.count).sum()
        };
        let notification_attention = badges.values().any(|b| b.attention);
        let update_alert = self.settings.update_notifications
            && !self.safe_mode
            && matches!(self.update, UpdateStatus::Available(_));
        let conflict_alert = controls::has_conflict_warning();
        let notification_rect = if !self.quiet_now()
            && (update_alert
                || conflict_alert
                || (self.settings.show_notification_badges
                    && (notification_count > 0 || notification_attention)))
        {
            let label = if update_alert {
                "↑".into()
            } else if conflict_alert {
                "!".into()
            } else if notification_count > 99 {
                "99+".into()
            } else if notification_count > 0 {
                notification_count.to_string()
            } else {
                "!".into()
            };
            let width = if label.len() > 2 { 23. } else { 17. };
            Some((
                Rect::from_min_size(pos2(status.right() - width, status.top()), vec2(width, 15.)),
                label,
            ))
        } else {
            None
        };
        let sr = ui.interact(status, Id::new("status"), Sense::click());
        let mut status_text = String::new();
        // A quiet grouped status capsule separates system controls from apps.
        let lit = controls::paced_fraction(
            &ctx,
            Id::new("dock-status-hover"),
            sr.hovered() || self.quick_open,
            self.animation_enabled(),
            self.animation_interval(),
        );
        p.rect_filled(status, 10.0, fg.gamma_multiply(0.08 * lit));
        if sr.clicked() {
            if notification_rect
                .as_ref()
                .is_some_and(|(r, _)| pointer.is_some_and(|p| r.contains(p)))
            {
                if update_alert {
                    actions.push(Action::Control(Control::View(Page::Notifications)));
                } else {
                    actions.push(Action::Notifications);
                }
            } else if self.settings.top_bar_enabled {
                actions.push(Action::Notifications);
            } else {
                actions.push(Action::ToggleQuick);
            }
        }
        if sr.secondary_clicked() {
            actions.push(Action::Notifications);
        }
        if self.settings.top_bar_enabled {
            // Leave the notification entry point in the dock; the other system
            // controls have moved to TopBar.
            // Use the same outlined bell as the notification center.
            controls::notification_bell(&p, status.center(), fg, 0.9);
            status_text = "Notifications".to_string();
        } else if vertical {
            let c = status.center();
            let y = status.top() + 14.0;
            draw_wifi(
                &p,
                pos2(c.x, y + 4.0),
                self.net.signal,
                self.net.ssid.is_some(),
                self.radios.wifi,
                self.net.internet,
                fg,
            );
            let battery = self
                .power
                .percent
                .map(|n| format!("{n}%"))
                .unwrap_or_else(|| {
                    if self.power.battery_present == Some(false) {
                        "AC".into()
                    } else {
                        "—".into()
                    }
                });
            p.text(
                pos2(c.x, y + 22.),
                Align2::CENTER_CENTER,
                battery,
                FontId::proportional(11.),
                fg,
            );
            if self.settings.show_clock {
                let now = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
                p.text(
                    pos2(c.x, y + 40.),
                    Align2::CENTER_CENTER,
                    format_clock(now.wHour, now.wMinute, self.settings.clock_24h),
                    FontId::proportional(10.),
                    fg,
                );
                p.text(
                    pos2(c.x, y + 55.),
                    Align2::CENTER_CENTER,
                    format!("{:02}/{:02}", now.wMonth, now.wDay),
                    FontId::proportional(10.),
                    fg,
                );
            }
            status_text = (if update_alert {
                "DesktopUI update available · Click the blue arrow to install"
            } else {
                "Open Control Center · Right-click for notifications"
            })
            .to_string();
        } else {
            let cy = status.center().y;
            draw_wifi(
                &p,
                pos2(status.left() + 15.0, cy + 6.0),
                self.net.signal,
                self.net.ssid.is_some(),
                self.radios.wifi,
                self.net.internet,
                fg,
            );
            draw_volume(
                &p,
                pos2(status.left() + 45.0, cy),
                self.audio.level,
                self.audio.muted,
                fg,
            );
            draw_battery(
                &p,
                pos2(status.left() + 77.0, cy - 7.0),
                self.power.percent,
                self.power.charging,
                self.power.ac_online,
                fg,
            );

            let battery_text = self
                .power
                .percent
                .map(|n| format!("{n}%"))
                .unwrap_or_else(|| {
                    if self.power.battery_present == Some(false) {
                        "AC".into()
                    } else {
                        "—".into()
                    }
                });
            p.text(
                pos2(status.left() + 77.0, cy + 7.0),
                Align2::CENTER_CENTER,
                battery_text,
                FontId::proportional(10.0),
                fg,
            );
            if update_alert {
                status_text =
                    "DesktopUI update available · Click the blue arrow to install".to_string();
            } else if !self.quick_open {
                let (b, detail) = controls::battery_label(&self.power);
                status_text = format!(
                    "{} · {}\n{}\n{}\nClick to open Control center · Right-click for notifications",
                    b,
                    detail,
                    if self.net.ssid.is_some() {
                        "Wi-Fi connected"
                    } else if self.net.internet {
                        "Internet connected · Wi-Fi signal unavailable"
                    } else {
                        "No internet reported"
                    },
                    if self.audio.available {
                        self.audio.device.as_str()
                    } else {
                        "Audio unavailable"
                    }
                );
            }
            if self.settings.show_clock {
                let now = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
                let clock = format_clock(now.wHour, now.wMinute, self.settings.clock_24h);
                p.text(
                    pos2(status.right() - 6.0, cy - 6.0),
                    Align2::RIGHT_CENTER,
                    clock,
                    FontId::proportional(13.0),
                    fg,
                );
                p.text(
                    pos2(status.right() - 6.0, cy + 9.0),
                    Align2::RIGHT_CENTER,
                    format!("{:02}/{:02}/{}", now.wMonth, now.wDay, now.wYear),
                    FontId::proportional(10.0),
                    fg.gamma_multiply(0.88),
                );
            }
        }
        if sr.hovered() && !status_text.is_empty() {
            status_tip = Some((status, status_text));
        }
        // egui's own popups are clipped by the dock's native region.
        if let Some((anchor, text)) =
            status_tip.filter(|_| self.settings.show_tooltips && !self.quick_open)
        {
            self.tooltip_rect =
                Some(self.paint_tooltip(&p, anchor, &text, fg, fill, border, lay.screen));
        }
        if let Some((r, label)) = notification_rect {
            p.rect_filled(
                r,
                7.5,
                if update_alert {
                    Color32::from_rgb(32, 105, 210)
                } else if conflict_alert {
                    Color32::from_rgb(163, 91, 15)
                } else {
                    Color32::from_rgb(206, 32, 50)
                },
            );
            p.text(
                r.center(),
                Align2::CENTER_CENTER,
                label,
                FontId::proportional(10.),
                Color32::WHITE,
            );
        }
        if self.page != Page::Launcher && (self.quick.v > 0.01 || self.quick_open) {
            self.draw_quick(ui, lay, actions);
        }
    }

    fn indicator_color(&self, fallback: Color32) -> Color32 {
        if self.settings.custom_indicator_color {
            let [r, g, b] = self.settings.indicator_color;
            Color32::from_rgb(r, g, b)
        } else {
            fallback
        }
    }

    /// Smooth an icon's position between frames. Every dock icon uses this.
    fn glide_icon(&self, ctx: &Context, id: Id, rect: Rect) -> Rect {
        let target = rect.center();
        let previous = ctx.data_mut(|d| d.get_temp::<Pos2>(id).unwrap_or(target));
        let dt = ctx.input(|i| i.stable_dt).clamp(0.001, 0.05);
        // Follow the pointer closely while magnified; glide when icons
        // are added, removed or reordered.
        let rate = 16.0 + 110.0 * self.hover.v.clamp(0.0, 1.0);
        let blend = 1.0
            - (-dt
                * rate
                * self.settings.animation_profile.speed()
                * self.settings.animation_speed)
                .exp();
        let center = previous + (target - previous) * blend;
        if center.distance(target) > 0.4 {
            ctx.request_repaint_after(self.animation_interval());
        }
        ctx.data_mut(|d| d.insert_temp(id, center));
        Rect::from_center_size(center, rect.size())
    }

    fn paint_icon(&self, p: &Painter, it: &AnimItem, rect: Rect, alpha: f32, fg: Color32) {
        if it.kind == ItemKind::TaskView {
            controls::task_view_icon(p, rect, fg, alpha);
            return;
        }
        let full_bin = self.recycle_count.is_some_and(|n| n > 0);
        let custom_art = it
            .custom_artwork_key
            .as_ref()
            .is_some_and(|key| self.icons.contains_key(key));
        if it.kind == ItemKind::Recycle
            && !custom_art
            && controls::recycle_bin_icon(p, rect, full_bin, alpha)
        {
            return;
        }
        // Without the embedded artwork, wait for the icon from Windows.
        if it.kind == ItemKind::Recycle && !self.icons.contains_key(&it.artwork_key) {
            let r = rect.shrink2(vec2(rect.width() * 0.23, rect.height() * 0.13));
            p.rect_filled(r, 5., Color32::from_rgb(142, 154, 169));
            p.rect_stroke(r, 5., Stroke::new(1.5_f32, fg));
            p.line_segment(
                [r.left_top() - vec2(3., 1.), r.right_top() + vec2(3., -1.)],
                Stroke::new(3.0_f32, fg),
            );
            if full_bin {
                p.text(
                    r.center(),
                    Align2::CENTER_CENTER,
                    "↻",
                    FontId::proportional(r.width() * 0.8),
                    Color32::WHITE,
                );
            }
            return;
        }
        if self.settings.icon_shadows
            && !self.settings.low_resource_mode
            && !self.gaming_active
            && !(self.settings.adaptive_effects && self.power.battery_saver)
        {
            p.rect_filled(
                rect.shrink(2.0).translate(vec2(0.0, 2.0)),
                rect.width() * 0.18,
                Color32::from_black_alpha(
                    ((if self.dock_light() {
                        38.0_f32
                    } else {
                        54.0_f32
                    }) * alpha) as u8,
                ),
            );
        }
        let rect = if it.kind == ItemKind::Minimized && self.settings.minimized_window_tiles {
            let frame = rect.shrink(2.);
            p.rect_filled(
                frame,
                4.,
                Color32::from_rgba_unmultiplied(104, 104, 104, (alpha * 220.) as u8),
            );
            p.rect_stroke(frame, 4., Stroke::new(1.0_f32, fg.gamma_multiply(alpha)));
            p.line_segment(
                [
                    frame.left_top() + vec2(2., 5.),
                    frame.right_top() + vec2(-2., 5.),
                ],
                Stroke::new(1.0_f32, fg.gamma_multiply(alpha * 0.65)),
            );
            Rect::from_center_size(frame.center() + vec2(0., 2.), frame.size() * 0.65)
        } else {
            rect
        };
        let rect = controls::icon_tile(p, rect, self.settings.icon_shape, self.dock_light(), alpha);
        match it
            .custom_artwork_key
            .as_ref()
            .and_then(|key| self.icons.get(key))
            .or_else(|| self.icons.get(&it.artwork_key))
        {
            Some(t) => {
                p.image(
                    t.id(),
                    rect,
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    Color32::WHITE.gamma_multiply(alpha),
                );
            }
            None => {
                p.rect_filled(
                    rect,
                    Rounding::same(rect.width() * 0.22),
                    fg.gamma_multiply(0.18 * alpha),
                );
                let _ = p.text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    it.name.chars().next().unwrap_or('?'),
                    FontId::proportional(rect.width() * 0.5),
                    fg.gamma_multiply(alpha),
                );
            }
        };
    }

    fn paint_tooltip(
        &self,
        p: &Painter,
        anchor: Rect,
        text: &str,
        fg: Color32,
        fill: Color32,
        border: Color32,
        screen: Rect,
    ) -> Rect {
        let text = text
            .lines()
            .map(|line| line.chars().take(60).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        let g = p.layout_no_wrap(text, FontId::proportional(self.settings.tooltip_size), fg);
        let size = g.size() + vec2(20.0, 10.0);
        let gap = 6.0;
        let center = match self.settings.dock_edge {
            DockEdge::Left => pos2(anchor.right() + gap + size.x / 2.0, anchor.center().y),
            DockEdge::Right => pos2(anchor.left() - gap - size.x / 2.0, anchor.center().y),
            DockEdge::Top => pos2(anchor.center().x, anchor.bottom() + gap + size.y / 2.0),
            DockEdge::Bottom => pos2(anchor.center().x, anchor.top() - gap - size.y / 2.0),
        };
        let half = size.min(screen.size()) / 2.0;
        let center = pos2(
            center
                .x
                .clamp(screen.left() + half.x, screen.right() - half.x),
            center
                .y
                .clamp(screen.top() + half.y, screen.bottom() - half.y),
        );
        let r = Rect::from_center_size(center, size).intersect(screen);
        let fade = if self.animation_enabled() && self.settings.animate_tooltips {
            let t = (self.tooltip_fade_at.elapsed().as_secs_f32() / 0.22).clamp(0.0, 1.0);
            if t < 1.0 {
                p.ctx().request_repaint_after(self.animation_interval());
            }
            0.35 + 0.65 * t
        } else {
            1.0
        };
        let alpha = (f32::from(self.settings.tooltip_opacity) * 2.55 * fade).round() as u8;
        let bg = if self.dock_light() {
            Color32::from_rgba_unmultiplied(250, 250, 250, alpha)
        } else {
            Color32::from_rgba_unmultiplied(40, 40, 40, alpha)
        };
        let _ = fill;
        p.rect_filled(r, Rounding::same(8.0), bg);
        p.rect_stroke(r, Rounding::same(8.0), Stroke::new(1.0_f32, border));
        p.galley(r.center() - g.size() / 2.0, g, fg);
        r
    }

    fn quick_rect(&self, lay: &DockLayout) -> Rect {
        if self.page == Page::Launcher {
            return lay.screen;
        }
        let dock = self
            .popup_dock
            .map(|r| r.translate(lay.screen.min.to_vec2()))
            .unwrap_or(lay.panel);
        crate::geometry::moved_popup(
            lay.screen,
            dock,
            self.docked_quick_rect(lay),
            self.panel_offset,
        )
    }

    /// Move the open panel with the pointer.
    fn drag_panel(&mut self, grab: &Response, rect: Rect, lay: &DockLayout) {
        if grab.double_clicked() {
            self.panel_offset = Vec2::ZERO;
            self.panel_drag = None;
        } else if grab.dragged() {
            let Some(pt) = grab.interact_pointer_pos() else {
                return;
            };
            let pointer = self.drag_pointer(pt, grab.ctx.pixels_per_point()) - lay.screen.min;
            // Start from where the panel really is, not from an offset that was
            // limited by the edge of the screen.
            let held = *self
                .panel_drag
                .get_or_insert(rect.min - self.docked_quick_rect(lay).min - pointer);
            self.panel_offset = held + pointer;
        } else {
            self.panel_drag = None;
            return;
        }
        grab.ctx.request_repaint();
    }

    /// The panel's place beside the dock, before the user moves it.
    fn docked_quick_rect(&self, lay: &DockLayout) -> Rect {
        let width = match self.page {
            Page::Launcher => controls::LAUNCHER_WIDTH,
            Page::Quick => controls::QUICK_WIDTH,
            _ => controls::WIDTH,
        };
        if self.settings.dock_edge.vertical() {
            let anchor = self
                .popup_dock
                .map(|r| r.translate(lay.screen.min.to_vec2()))
                .unwrap_or(lay.panel);
            return crate::geometry::side_popup(
                lay.screen,
                anchor,
                self.settings.dock_edge == DockEdge::Left,
                width,
                self.flyout_h(),
            );
        }
        crate::geometry::dock_popup(
            lay.screen,
            self.popup_dock
                .map(|r| r.translate(lay.screen.min.to_vec2()))
                .unwrap_or(lay.panel),
            // Align the smaller Control Center with the dock's status edge.
            // Detail pages keep their original width and frozen anchor.
            if self.page == Page::Quick {
                None
            } else {
                self.popup_x.map(|x| x + lay.screen.left())
            },
            width,
            self.flyout_h(),
        )
    }
    /// Upload artwork only when the worker publishes new pixels.
    fn receive_media(&mut self, ctx: &Context) {
        let wanted = self.settings.show_media
            || (self.settings.top_bar_enabled && self.settings.top_bar_media)
            || self.settings.cc_always_media
            || self.settings.shortcuts.enabled
            || self.quick_open
            || self.secondary_panel.is_some();
        if !wanted {
            if self.media_active {
                (self.media_tx, self.media_rx) = platform::media::inactive_channels();
                self.media_active = false;
                self.media_retry_at = Instant::now()
                    .checked_sub(Duration::from_secs(15))
                    .unwrap_or_else(Instant::now);
                self.media = None;
                self.media_artwork = None;
                self.media_text_widths = controls::MediaTextWidths::default();
            }
            return;
        }
        if !self.media_active {
            if self.media_retry_at.elapsed() < Duration::from_secs(15) {
                ctx.request_repaint_after(
                    Duration::from_secs(15)
                        - self.media_retry_at.elapsed().min(Duration::from_secs(15)),
                );
                return;
            }
            (self.media_tx, self.media_rx) = platform::media::spawn(ctx.clone());
            self.media_active = true;
            self.media_retry_at = Instant::now();
        }
        let mut measure_changed = false;
        loop {
            let media = match self.media_rx.try_recv() {
                Ok(media) => media,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.media_active = false;
                    self.media_retry_at = Instant::now();
                    self.media = None;
                    self.media_artwork = None;
                    self.media_text_widths = controls::MediaTextWidths::default();
                    ctx.request_repaint_after(Duration::from_secs(15));
                    controls::record_diagnostic("Recovery: media worker disconnected");
                    break;
                }
            };
            measure_changed |= self
                .media
                .as_ref()
                .map(|m| (&m.title, &m.artist, &m.source_name))
                != media
                    .as_ref()
                    .map(|m| (&m.title, &m.artist, &m.source_name));
            let old_icon = self.media.as_ref().and_then(|m| m.artwork.as_ref());
            let new_icon = media.as_ref().and_then(|m| m.artwork.as_ref());
            let changed = match (old_icon, new_icon) {
                (Some(old), Some(new)) => !Arc::ptr_eq(old, new),
                (None, None) => false,
                _ => true,
            };
            if changed {
                self.media_artwork = new_icon.map(|icon| {
                    ctx.load_texture(
                        "media-track-artwork",
                        ColorImage::from_rgba_premultiplied(icon.size, &icon.rgba),
                        TextureOptions::LINEAR,
                    )
                });
            }
            measure_changed |= self.media.as_ref().map(|m| (m.kind, m.site, &m.source_id))
                != media.as_ref().map(|m| (m.kind, m.site, &m.source_id));
            self.media = media;
        }
        self.finish_picture_in_picture();
        // The icon can arrive late or be dropped from the cache, so keep asking.
        if measure_changed || self.media_logo_at.elapsed() > Duration::from_secs(5) {
            self.media_logo_at = Instant::now();
            self.media_logo = self.find_media_logo();
            self.request_site_icon();
            if let Some(path) = self.media_logo.clone() {
                self.request_icon(path);
            }
        }
        let ppp = ctx.pixels_per_point();
        if measure_changed || (ppp - self.media_measure_ppp).abs() > 0.01 {
            self.media_measure_ppp = ppp;
            self.media_text_widths = self
                .media
                .as_ref()
                .map_or_else(controls::MediaTextWidths::default, |media| {
                    controls::measure_media_text(ctx, media)
                });
        }
    }

    /// Advance magnification and icon animations. Both the desktop dock and the
    /// dock shown under the launcher call this, so neither one freezes.
    fn animate_dock(
        &mut self,
        ctx: &Context,
        screen: Rect,
        ptr: Option<Pos2>,
        in_zone: bool,
        dt: f32,
    ) -> bool {
        let mut pointer_moving = false;
        if let Some(p) = ptr {
            if in_zone && self.dragging.is_none() && !self.previews.is_open() {
                let target = if self.settings.dock_edge.vertical() {
                    p.y - screen.top()
                } else {
                    p.x - screen.left()
                };
                self.mag_x = if !self.animation_enabled()
                    || self.hover.v < 0.05
                    || (target - self.mag_x).abs() < 0.25
                {
                    target
                } else {
                    self.mag_x
                        + (target - self.mag_x)
                            * (1.0
                                - (-dt
                                    * if self.settings.elastic_magnification {
                                        32.0
                                    } else {
                                        70.0
                                    })
                                .exp())
                };
                pointer_moving = (target - self.mag_x).abs() >= 0.25
                    && self.animation_enabled()
                    && self.settings.magnification > 1.;
            }
        }

        let mut moving = pointer_moving;
        if self.animation_enabled() {
            moving |= self
                .hover
                .step(if in_zone { 1.0 } else { 0.0 }, dt, 240.0, 1.0);
            moving |= self
                .quick
                .step(if self.quick_open { 1.0 } else { 0.0 }, dt, 300.0, 0.95);
            for it in &mut self.items {
                if !self.settings.smooth_dock_resize {
                    it.presence = Spring::at(if it.alive { 1.0 } else { 0.0 });
                    continue;
                }
                moving |= it.presence.step(
                    if it.alive { 1.0 } else { 0.0 },
                    dt,
                    230.0 * self.settings.animation_speed * self.settings.animation_profile.speed(),
                    if self.settings.animation_profile == crate::settings::AnimationProfile::Playful
                    {
                        0.62
                    } else {
                        0.95
                    },
                );
            }
        } else {
            self.hover = Spring::at(0.0);
            self.quick = Spring::at(if self.quick_open { 1.0 } else { 0.0 });
            for it in &mut self.items {
                it.presence = Spring::at(if it.alive { 1.0 } else { 0.0 });
            }
            moving = false;
        }
        self.items.retain(|i| i.alive || i.presence.v > 0.01);
        self.launching
            .retain(|_, t| t.elapsed() < Duration::from_secs(8));
        self.minimizing
            .retain(|_, t| t.elapsed() < Duration::from_millis(350));
        if self.animation_enabled() && self.settings.minimize_feedback {
            if self.window_motion.tick() {
                ctx.request_repaint_after(self.animation_interval());
            }
        } else {
            self.window_motion.hide();
        }
        if self.animation_enabled()
            && self.settings.minimize_feedback
            && !self.minimizing.is_empty()
        {
            moving = true;
        }
        if self.animation_enabled()
            && self
                .launching
                .values()
                .any(|t| t.elapsed() < Duration::from_millis(1150))
        {
            moving = true;
        }
        moving
    }

    // Use the existing, working root GL surface rather than a second GL viewport.
    /// Delay the opening animation while the window is first being sized, but
    /// never restart it for a launcher that has already been on screen.
    fn hold_launcher_fade(&mut self) {
        if self
            .launcher_opened_at
            .is_some_and(|at| at.elapsed() < Duration::from_millis(400))
        {
            self.launcher_opened_at = Some(Instant::now());
        }
    }

    fn draw_launcher_window(&mut self, ctx: &Context, dt: f32) {
        self.dock_acrylic.hide();
        platform::clickaway::set_active(false);
        let glass = self.window_glass_allowed() && self.native_switches.pending.is_none();
        if !glass {
            self.quick_acrylic.hide();
        }
        // Keep the same monitor-sized native drawable used by the dock.
        // Do not send winit resize commands: they can race Win32 placement.
        if let Some(mon) = self.monitors.get(self.settings.monitor) {
            let r = mon.full;
            // One pixel short of the monitor on purpose. An OpenGL window that covers
            // the whole screen can be promoted to fullscreen presentation, and then
            // Snipping Tool captures a stale frame instead of the launcher.
            let next = (r.left, r.top, r.right - r.left, r.bottom - r.top - 1);
            if self.last_place != next {
                self.quick_acrylic.hide();
                if !appearance::set_hit_regions(self.hwnd, &[]) {
                    ctx.request_repaint_after(Duration::from_millis(16));
                    self.hold_launcher_fade();
                    return;
                }
                self.last_hit.clear();
                if appearance::place(self.hwnd, next.0, next.1, next.2, next.3) {
                    self.last_place = next;
                    self.last_hit.clear();
                }
                ctx.request_repaint();
                self.hold_launcher_fade();
                return;
            }
            let size = ctx.screen_rect().size() * ctx.pixels_per_point();
            if (size.x - next.2 as f32).abs() > 2.0 || (size.y - next.3 as f32).abs() > 2.0 {
                ctx.request_repaint();
                self.hold_launcher_fade();
                return;
            }
            let hit = vec![crate::geometry::HitRegion::rect((0, 0, next.2, next.3))];
            if self.last_hit != hit && appearance::set_hit_regions(self.hwnd, &hit) {
                self.last_hit = hit;
                self.native_hidden = false;
            }
        }
        let mut commands = Vec::new();
        let mut actions = Vec::new();
        let screen = ctx.screen_rect();
        // Reserve space using the resting dock so magnification never reflows the grid.
        let resting = self.layout(screen, 0.0, self.mag_x);
        let ptr = ctx.input(|i| i.pointer.hover_pos());
        let in_zone = self.dock_drag.is_none()
            && (self.dragging.is_some()
                || ptr.is_some_and(|p| resting.panel.expand(self.head().max(30.0)).contains(p)));
        let moving = self.animate_dock(ctx, screen, ptr, in_zone, dt);
        let axis = if self.settings.dock_edge.vertical() {
            screen.top()
        } else {
            screen.left()
        };
        let lay = self.layout(screen, self.hover.v, self.mag_x + axis);
        self.last_panel = lay.panel;
        let mut bounds = screen;
        let panel = resting.panel;
        match self.settings.dock_edge {
            DockEdge::Bottom => bounds.max.y = panel.top() - 12.0,
            DockEdge::Top => bounds.min.y = panel.bottom() + 12.0,
            DockEdge::Left => bounds.min.x = panel.right() + 12.0,
            DockEdge::Right => bounds.max.x = panel.left() - 12.0,
        }
        if self.settings.top_bar_enabled {
            bounds.min.y = bounds.min.y.max(screen.top() + 34.0);
        }
        if bounds.width() < 320.0 || bounds.height() < 240.0 {
            bounds = screen;
        }
        let progress = if self.settings.animations
            && !self.motion_reduced()
            && !self.settings.low_resource_mode
        {
            self.launcher_opened_at.map_or(1.0_f32, |at| {
                (at.elapsed().as_secs_f32() / 0.26).clamp(0.0, 1.0)
            })
        } else {
            1.0
        };
        let ease = 1.0 - (1.0 - progress).powi(3);
        if glass && !self.last_hit.is_empty() {
            let (x, y, w, h) = self.last_place;
            self.quick_acrylic.set_tint(controls::QUICK_TINT);
            self.quick_acrylic
                .set_blur_sigma(Some(controls::QUICK_BLUR_SIGMA));
            self.quick_acrylic.set_opacity(controls::QUICK_BLUR);
            self.quick_acrylic.show(self.hwnd, x, y, w, h, 0, false);
        }
        // The launcher's text is always white, so its glass is always dark.
        controls::set_surface_glass(
            ctx,
            self.quick_acrylic
                .active()
                .then(|| controls::glass_fill(&self.settings, false)),
        );
        self.panel_input.catalogue_revision = self.catalogue_revision;
        ctx.data_mut(|d| d.insert_temp(Id::new("primary-launcher-presentation"), (bounds, ease)));
        CentralPanel::default()
            .frame(Frame::none().fill(if self.quick_acrylic.active() {
                Color32::TRANSPARENT
            } else {
                Color32::from_rgb(45, 53, 68)
            }))
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                controls::launcher(
                    ui,
                    rect,
                    self.light,
                    &self.launcher_apps,
                    &self.file_search,
                    &self.recent_documents,
                    &self.settings,
                    &self.icons,
                    &mut self.panel_input,
                    self.launcher_loading,
                    self.notice.as_ref().map(|(s, _)| s.as_str()),
                    &mut commands,
                );
                // Dock widgets are registered after launcher widgets, in a separate
                // child with a stable identity and dock-only hit bounds.
                let mut dock_ui = ui.new_child(
                    UiBuilder::new()
                        .id_salt("launcher-visible-dock")
                        .max_rect(lay.panel)
                        .layout(Layout::top_down(Align::Min)),
                );
                dock_ui.set_clip_rect(ui.clip_rect());
                self.draw(&mut dock_ui, &lay, &mut actions);
            });
        ctx.data_mut(|d| d.remove::<(Rect, f32)>(Id::new("primary-launcher-presentation")));
        for command in commands {
            self.control(command, ctx);
        }
        for action in actions {
            self.handle(action, ctx, &lay);
        }
        self.draw_secondary_docks(ctx);
        // Separate windows stay alive only if they are drawn every frame.
        self.draw_settings_window(ctx);
        self.draw_display_identification(ctx);
        self.draw_welcome(ctx);
        self.draw_whats_new(ctx);
        if progress < 1.0 || moving {
            ctx.request_repaint();
        }
        ctx.request_repaint_after(Duration::from_millis(16));
    }

    fn draw_quick(&mut self, ui: &mut Ui, lay: &DockLayout, actions: &mut Vec<Action>) {
        if self.page == Page::Preferences {
            controls::set_display_info(ui.ctx(), &self.monitors);
        }
        let rect = self.quick_rect(lay);
        if rect.height() < 100.0 || rect.width() < 200.0 {
            return;
        }
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(rect)
                .layout(Layout::top_down(Align::Min)),
        );
        child.set_clip_rect(ui.clip_rect().intersect(rect));
        // No positional slide animation; it shifts clickable targets.
        child.set_opacity(self.quick.v.clamp(0.0, 1.0));
        let grab = controls::panel_grab(&mut child, rect, self.page == Page::Quick);
        self.drag_panel(&grab, rect, lay);
        let mut commands = Vec::new();
        let notice = self.notice.as_ref().map(|(s, _)| s.as_str());
        let state = controls::State {
            power: &self.power,
            audio: &self.audio,
            net: &self.net,
            radios: &self.radios,
            native_switches: self.native_switches,
            brightness: self.brightness,
            health: self.battery_health,
            notice,
            light: self.light,
        };
        self.panel_input.catalogue_revision = self.catalogue_revision;
        controls::set_surface_glass(
            child.ctx(),
            self.quick_acrylic
                .active()
                .then(|| controls::glass_fill(&self.settings, self.light)),
        );
        match self.page {
            Page::Preferences => controls::preferences(
                &mut child,
                rect,
                &self.settings,
                self.light,
                self.monitors.len(),
                self.startup,
                notice,
                &self.update,
                &mut commands,
            ),
            Page::Quick => {
                if let Some(action) = controls::quick_with_preferences(
                    &mut child,
                    rect,
                    state,
                    &self.settings,
                    self.quick_acrylic.active(),
                    self.show_popup_media(),
                    self.media.as_ref(),
                    self.media_picture(),
                    &mut commands,
                ) {
                    if let Some(media) = self.media.as_ref() {
                        actions.push(Action::Media(platform::media::Command {
                            source_id: media.source_id.clone(),
                            action,
                        }));
                    }
                }
            }
            Page::Launcher => controls::launcher(
                &mut child,
                rect,
                self.light,
                &self.launcher_apps,
                &self.file_search,
                &self.recent_documents,
                &self.settings,
                &self.icons,
                &mut self.panel_input,
                self.launcher_loading,
                notice,
                &mut commands,
            ),
            Page::Tray => controls::tray_panel(
                &mut child,
                rect,
                self.light,
                &self.settings,
                &self.icons,
                &state,
                &mut commands,
            ),
            Page::FolderStack => controls::folder_stack(
                &mut child,
                rect,
                self.light,
                self.folder.as_deref(),
                self.destination_title.as_deref(),
                &self.folder_entries,
                self.folder_error.as_deref(),
                self.settings.folder_stack_list,
                self.settings.folder_stack_fan,
                self.settings.stack_columns,
                self.settings.stack_icons && !self.settings.low_resource_mode,
                &self.icons,
                self.animation_interval(),
                if self.animation_enabled() && self.settings.animated_stacks {
                    (self.folder_animation_at.elapsed().as_secs_f32()
                        * 5.0
                        * self.settings.animation_profile.speed())
                    .clamp(0.0, 1.0)
                } else {
                    1.0
                },
                &mut commands,
            ),
            Page::Notifications => {
                let badges = &self.frame_badges;
                let rows: Vec<_> = self
                    .notification_model
                    .iter()
                    .filter_map(|it| {
                        badges
                            .get(&it.key)
                            .map(|b| (it.key.clone(), it.name.clone(), *b))
                    })
                    .collect();
                controls::notification_panel(
                    &mut child,
                    rect,
                    self.light,
                    &rows,
                    &self.icons,
                    &self.badge_history,
                    self.settings.do_not_disturb,
                    self.animation_enabled(),
                    (self.settings.update_notifications && !self.safe_mode).then_some(&self.update),
                    &mut commands,
                );
            }
            Page::Wifi => controls::wifi_panel(
                &mut child,
                rect,
                self.light,
                &self.radios,
                &self.wifi_list,
                &mut self.panel_input,
                &mut commands,
            ),
            Page::Bluetooth => controls::bluetooth_panel(
                &mut child,
                rect,
                self.light,
                &self.radios,
                &self.bluetooth_list,
                &mut self.panel_input,
                &mut commands,
            ),
            page => controls::extra_panel(
                &mut child,
                rect,
                self.light,
                page,
                state,
                &self.audio_outputs,
                &mut commands,
            ),
        }
        actions.extend(commands.into_iter().map(Action::Control));
    }

    fn notify(&mut self, message: String) {
        if self
            .notice
            .as_ref()
            .is_some_and(|(old, at)| old == &message && at.elapsed() < Duration::from_secs(2))
        {
            return;
        }
        controls::record_diagnostic(&message);
        self.notice = Some((message, Instant::now()));
    }
    fn apply_theme(&mut self, ctx: &Context) {
        self.light = match self.settings.theme {
            Theme::System => self.system_light,
            Theme::Light => true,
            Theme::Dark => false,
        };
        shell::set_confirmation_theme(self.light);
        ctx.set_visuals(if self.light {
            Visuals::light()
        } else {
            Visuals::dark()
        });
    }
    fn refresh_controls(&mut self) {
        let _ = self.audio_tx.try_send(AudioCmd::Refresh);
        let _ = self.radio_tx.try_send(RadioCmd::Refresh);
        let _ = self
            .brightness_tx
            .try_send(BrightnessCmd::Refresh(self.settings.monitor));
        self.brightness_at = Instant::now();
    }
    fn scan_wifi(&mut self) {
        if !self.wifi_list.busy && self.radios.wifi != Some(false) {
            self.wifi_list.busy = true;
            if self.wifi_tx.try_send(wifi::Cmd::Scan).is_err() {
                self.wifi_list.busy = false;
                self.wifi_list.message = Some("Wi-Fi worker is unavailable.".into());
            }
        }
    }
    fn scan_bluetooth(&mut self) {
        if !self.bluetooth_list.busy && self.radios.bluetooth != Some(false) {
            self.bluetooth_list.busy = true;
            if self.bluetooth_tx.try_send(bluetooth::Cmd::Scan).is_err() {
                self.bluetooth_list.busy = false;
                self.bluetooth_list.message = Some("Bluetooth worker is unavailable.".into());
            }
        }
    }
    fn flush_file_search(&mut self, ctx: &Context) {
        let Some(req) = self.pending_file_search.take() else {
            return;
        };
        if req.id != self.file_search_id {
            return;
        }
        match self.file_search_tx.try_send(req) {
            Ok(()) => {}
            Err(mpsc::TrySendError::Full(req)) => {
                self.pending_file_search = Some(req);
                ctx.request_repaint_after(Duration::from_millis(100));
            }
            Err(mpsc::TrySendError::Disconnected(_)) => {
                self.file_search.busy = false;
                self.file_search_tx = platform::file_search::spawn(self.bus_tx.clone());
                self.notify("File search worker restarted. Change your query to retry.".into());
            }
        }
    }

    fn refresh_launcher(&mut self) {
        if !self.launcher_loading && self.launcher_deadline.is_none() {
            if self.launcher_tx.try_send(()).is_ok() {
                self.launcher_loading = true;
                self.launcher_deadline = Some(Instant::now() + Duration::from_secs(15));
            }
        }
    }
    fn open_app_recent(&mut self, item_name: String, path: PathBuf, window: Option<AppWindow>) {
        if self.safe_mode || !self.settings.recent_jump_lists {
            return;
        }
        // AppsFolder targets already contain an explicit app identity. Never
        // guess an application ID from its display name or executable hash.
        let target = path.to_string_lossy();
        let id = target
            .get(..17)
            .filter(|prefix| prefix.eq_ignore_ascii_case("shell:AppsFolder\\"))
            .and_then(|_| target.get(17..))
            .map(str::to_owned);
        self.destination_request = self.destination_request.wrapping_add(1);
        self.folder = None;
        self.destination_title = Some(format!("Recent · {item_name}"));
        self.folder_entries.clear();
        self.folder_error = Some("Loading recent destinations…".into());
        self.folder_animation_at = Instant::now();
        if self
            .extras_tx
            .send(platform::dock_extras::Command::AppRecent(
                self.destination_request,
                id,
                window,
            ))
            .is_err()
        {
            self.folder_error = Some("Recent destination worker is unavailable.".into());
        }
        self.open_page(Page::FolderStack);
    }
    fn open_stack(&mut self, path: PathBuf) {
        self.destination_title = None;
        self.destination_request = self.destination_request.wrapping_add(1);
        self.folder_animation_at = Instant::now();
        self.folder = Some(path.clone());
        self.folder_entries.clear();
        self.folder_error = None;
        let _ = self.extras_tx.send(platform::dock_extras::Command::Folder(
            self.destination_request,
            path,
            self.settings.stack_sort,
        ));
        self.open_page(Page::FolderStack);
    }
    fn open_page(&mut self, page: Page) {
        if page == Page::Launcher {
            if !self.quick_open || self.page != Page::Launcher {
                self.launcher_opened_at = Some(Instant::now());
                self.launcher_previous_foreground =
                    appearance::foreground_window().filter(|hwnd| *hwnd != self.hwnd.0 as isize);
            }
            // Never retain a desktop-wide drag region while a text field is open.
            self.dragging = None;
            self.dock_drag = None;
            self.last_hit.clear();
        }
        if page != Page::Launcher || !self.quick_open || self.page != Page::Launcher {
            self.cancel_file_search();
        }
        if page != Page::FolderStack && self.destination_title.take().is_some() {
            self.destination_request = self.destination_request.wrapping_add(1);
            self.folder_entries.clear();
            self.folder_error = None;
        }
        self.secondary_panel = None;
        if page != Page::Quick {
            self.quick_acrylic.hide();
        }
        if page == Page::Launcher && self.settings.recent_documents {
            let _ = self.extras_tx.send(platform::dock_extras::Command::Recent);
        }
        self.previews.dismiss();
        if self.settings.edge_suppression_enabled() {
            platform::taskbar_visibility::nudge();
            appearance::keep_topmost(self.hwnd);
        }
        let starting = !self.quick_open || self.page == Page::Launcher || page == Page::Launcher;
        if starting && self.last_panel.is_positive() {
            self.popup_x = Some(if page == Page::Launcher {
                self.last_panel.left()
            } else {
                self.last_panel.right() - controls::WIDTH
            });
            // Freeze the anchor while a panel is open. Only the settings page can
            // resize the dock meanwhile, so only that leaves room for it to grow.
            let mut anchor = self.last_panel;
            match self.settings.dock_edge {
                _ if page != Page::Preferences => {}
                DockEdge::Bottom => anchor.min.y = (anchor.bottom() - 116.).min(anchor.top()),
                DockEdge::Top => anchor.max.y = (anchor.top() + 116.).max(anchor.bottom()),
                DockEdge::Left => anchor.max.x = (anchor.left() + 116.).max(anchor.right()),
                DockEdge::Right => anchor.min.x = (anchor.right() - 116.).min(anchor.left()),
            }
            self.popup_dock = Some(anchor);
        }
        if self.page != page {
            self.panel_input.clear_sensitive();
        }
        self.quick_waiting |= !self.quick_open && self.quick.v <= 0.01;
        self.quick_open = true;
        self.page = page;
        self.detail_refresh_at = Instant::now();
        appearance::set_interactive(
            self.hwnd,
            matches!(
                page,
                Page::Preferences | Page::Wifi | Page::Bluetooth | Page::Launcher
            ),
        );
        match page {
            Page::Launcher => {
                self.panel_input.frequent = if self.settings.show_frequent_apps {
                    self.frequent_apps
                        .iter()
                        .map(|(k, (n, _))| (k.clone(), *n))
                        .collect()
                } else {
                    HashMap::new()
                };
                self.panel_input.search.clear();
                self.panel_input.search_kind = controls::SearchKind::Apps;
                self.panel_input.launcher_page = 0;
                self.panel_input.launcher_folder = None;
                self.panel_input.launcher_drag = None;
                self.file_search_id = self.file_search_id.wrapping_add(1);
                self.file_search = FileSearchResult::default();
                self.panel_input.autofocus = true;
                if self
                    .launcher_refreshed
                    .is_none_or(|t| t.elapsed() > Duration::from_secs(90))
                {
                    self.refresh_launcher();
                }
            }
            Page::Wifi => self.scan_wifi(),
            Page::Bluetooth => self.scan_bluetooth(),
            Page::Quick | Page::Sound | Page::Display => self.refresh_controls(),
            _ => {}
        }
    }
    fn open_panel(&mut self, settings: bool) {
        if settings {
            self.welcome_open = false;
            self.previews.dismiss();
            if self.quick_open {
                self.close_panel();
            }
            self.settings_open = true;
            self.settings_focus = true;
        } else {
            self.open_page(Page::Quick);
        }
    }

    fn window_glass_allowed(&self) -> bool {
        self.settings.control_center_blur
            && !self.settings.low_resource_mode
            && !self.gaming_active
            && !self.safe_mode
    }

    /// Fill for a normal window, once its blur is really showing.
    fn window_fill(&self, glass: &appearance::WindowGlass) -> Option<Color32> {
        glass
            .active()
            .then(|| controls::glass_fill(&self.settings, self.light))
    }

    fn draw_welcome(&mut self, ctx: &Context) {
        if !self.welcome_open || self.safe_mode {
            self.welcome_glass.hide();
            return;
        }
        let mut close = false;
        let mut open_settings = false;
        let mut import_pins = false;
        let mut show_next_time = self.settings.show_welcome;
        let fill = self.window_fill(&self.welcome_glass);
        ctx.show_viewport_immediate(
            ViewportId::from_hash_of("desktopui-welcome"),
            ViewportBuilder::default()
                .with_title("Welcome to DesktopUI")
                .with_inner_size([560.0, 560.0])
                .with_transparent(true)
                .with_min_inner_size([480.0, 370.0])
                .with_resizable(true)
                .with_taskbar(true),
            |child, class| {
                if class == ViewportClass::Embedded
                    || child.input(|i| i.viewport().close_requested())
                {
                    close = true;
                    return;
                }
                controls::set_surface_glass(child, fill);
                let action = controls::welcome_window(
                    child,
                    &self.settings,
                    self.light,
                    &mut show_next_time,
                    self.pin_import_rx.is_some(),
                    self.pin_import_status.as_deref(),
                );
                close |= action.done || action.open_settings;
                open_settings |= action.open_settings;
                import_pins |= action.import_pins;
            },
        );
        let allowed =
            self.window_glass_allowed() && !self.settings.high_contrast_settings && !close;
        if self
            .welcome_glass
            .follow("Welcome to DesktopUI", allowed, self.light)
        {
            ctx.request_repaint();
        }
        if self.settings.show_welcome != show_next_time {
            self.settings.show_welcome = show_next_time;
            self.save_at = Some(Instant::now());
        }
        if close {
            self.welcome_open = false;
        }
        if import_pins {
            self.control(Control::ImportTaskbarPins, ctx);
        }
        if open_settings {
            self.open_panel(true);
        }
    }

    fn draw_whats_new(&mut self, ctx: &Context) {
        if !self.whats_new_open || self.safe_mode {
            self.whats_new_glass.hide();
            return;
        }
        let mut close = false;
        let mut fallback_page = false;
        let fill = self.window_fill(&self.whats_new_glass);
        ctx.show_viewport_immediate(
            ViewportId::from_hash_of("desktopui-whats-new"),
            ViewportBuilder::default()
                .with_title("What's new in DesktopUI")
                .with_inner_size([660.0, 580.0])
                .with_transparent(true)
                .with_min_inner_size([440.0, 340.0])
                .with_resizable(true)
                .with_taskbar(true),
            |child, class| {
                if class == ViewportClass::Embedded {
                    close = true;
                    fallback_page = true;
                    return;
                }
                if child.input(|i| i.viewport().close_requested()) {
                    close = true;
                    return;
                }
                controls::set_surface_glass(child, fill);
                close |= controls::whats_new_window(child, &self.settings, self.light);
            },
        );
        let allowed =
            self.window_glass_allowed() && !self.settings.high_contrast_settings && !close;
        if self
            .whats_new_glass
            .follow("What's new in DesktopUI", allowed, self.light)
        {
            ctx.request_repaint();
        }
        if close {
            self.whats_new_open = false;
            if crate::startup_health::whats_new_pending() {
                if let Err(e) = crate::startup_health::acknowledge_whats_new() {
                    self.notify(format!(
                        "Failed · Could not save release acknowledgement: {e}"
                    ));
                }
            }
        }
        if fallback_page {
            self.settings_tab = controls::SettingsTab::Updates;
            controls::open_whats_new_page(ctx);
            self.open_panel(true);
        }
    }

    fn draw_settings_window(&mut self, ctx: &Context) {
        if !self.settings_open {
            self.settings_visible = false;
            self.settings_display_cache.clear();
            self.settings_glass.hide();
            return;
        }
        let id = ViewportId::from_hash_of("desktopui-settings-window");
        if self.settings_display_cache != self.monitors {
            controls::set_display_info(ctx, &self.monitors);
            self.settings_display_cache.clone_from(&self.monitors);
        }
        let mut commands = Vec::new();
        let mut closed = false;
        let focus = std::mem::take(&mut self.settings_focus);
        let mut settings_minimized = false;
        let fill = self.window_fill(&self.settings_glass);
        ctx.show_viewport_immediate(
            id,
            ViewportBuilder::default()
                .with_title("DesktopUI Settings")
                .with_inner_size([920.0, 650.0])
                .with_min_inner_size([480.0, 370.0])
                .with_decorations(false)
                .with_transparent(true)
                .with_resizable(true)
                .with_taskbar(true),
            |child, class| {
                if class == ViewportClass::Embedded {
                    closed = true;
                    return;
                }
                if child.input(|i| i.viewport().close_requested()) {
                    closed = true;
                    return;
                }
                if focus {
                    child.send_viewport_cmd(ViewportCommand::Minimized(false));
                    child.send_viewport_cmd(ViewportCommand::Focus);
                }
                let visible = focus || !child.input(|i| i.viewport().minimized == Some(true));
                settings_minimized = self.settings_visible && !visible;
                self.settings_visible = visible;
                if !self.settings_visible {
                    return;
                }
                controls::set_compatibility(
                    child,
                    controls::Compatibility {
                        brightness: self.brightness.is_some(),
                        acrylic: self.quick_acrylic.support_status(),
                        airplane: self.native_switches.airplane,
                        night_light: self.native_switches.night_light,
                        safe_mode: self.safe_mode,
                        monitors: self.monitors.len(),
                    },
                );
                controls::set_release_safety_state(
                    child,
                    controls::ReleaseSafetyState {
                        preview_seconds: self.desktop_preview.as_ref().map(|(_, until)| {
                            until
                                .saturating_duration_since(Instant::now())
                                .as_secs()
                                .saturating_add(1)
                        }),
                        history: self
                            .preference_history
                            .iter()
                            .rev()
                            .map(|(_, names)| names.clone())
                            .collect(),
                        presentation: self.presentation,
                        remote: self.environment.remote,
                        os_reduced_motion: self.environment.reduced_motion,
                        constrained_memory: self.environment.memory_constrained,
                        idle_displays: self.activity.count(),
                        idle_session: self.activity.user_idle,
                        health_misses: platform::health_monitor::missed(),
                        paused: self.integration_pause.is_some(),
                        texture_bytes: self
                            .icons
                            .values()
                            .map(|icon| {
                                let [w, h] = icon.size();
                                w.saturating_mul(h).saturating_mul(4)
                            })
                            .sum(),
                        settings_pending: self.writer.pending(),
                        repair_pending: self.pin_repair_rx.is_some(),
                    },
                );
                controls::set_surface_glass(child, fill);
                controls::settings_window(
                    child,
                    &self.settings,
                    self.light,
                    self.monitors.len(),
                    self.startup,
                    self.notice.as_ref().map(|(s, _)| s.as_str()),
                    &self.update,
                    &mut self.settings_tab,
                    &mut commands,
                );
            },
        );
        let allowed = self.window_glass_allowed()
            && !self.settings.high_contrast_settings
            && !closed
            && self.settings_visible;
        if self
            .settings_glass
            .follow("DesktopUI Settings", allowed, self.light)
        {
            ctx.request_repaint();
        }
        if closed {
            self.settings_open = false;
            self.settings_visible = false;
            self.settings_display_cache.clear();
        }
        // Dispatch through the dock context, so Quit and theme changes target the root.
        for command in commands {
            self.control(command, ctx);
        }
    }

    fn cancel_file_search(&mut self) {
        platform::file_search::cancel();
        self.pending_file_search = None;
        self.file_search_id = self.file_search_id.wrapping_add(1);
        self.file_search = FileSearchResult::default();
    }

    fn close_panel(&mut self) {
        self.cancel_file_search();
        self.panel_input.autofocus = false;
        if self.destination_title.take().is_some() {
            self.destination_request = self.destination_request.wrapping_add(1);
            self.folder_entries.clear();
            self.folder_error = None;
        }
        // Otherwise the glass fades out together with the panel.
        if self.page == Page::Launcher || !self.quick_acrylic.can_fade() {
            self.quick_acrylic.hide();
        }
        self.quick_waiting = false;
        self.quick_open = false;
        if self.page == Page::Launcher {
            self.launcher_opened_at = None;
            // A closed launcher must not retain a full-screen input region.
            self.page = Page::Quick;
            self.quick = Spring::at(0.0);
            self.popup_x = None;
            self.popup_dock = None;
            self.panel_input.launcher_drag = None;
            self.panel_input.launcher_folder = None;
            self.tooltip_rect = None;
            if appearance::set_hit_regions(self.hwnd, &[]) {
                self.last_hit.clear();
            }
        }
        // Preserve the anchor throughout the closing animation.
        self.panel_input.clear_sensitive();
        appearance::set_interactive(self.hwnd, false);
        if let Some(previous) = self.launcher_previous_foreground.take() {
            appearance::restore_foreground(self.hwnd, previous);
        }
    }
    fn media_shortcut(&mut self, shortcut: crate::shortcuts::ShortcutAction) {
        use crate::shortcuts::ShortcutAction;
        use platform::media::{Action, Command};
        // A media command targets only the session shown in the dock, never
        // another application if that session disappears.
        let Some(media) = self.media.as_ref() else {
            return;
        };
        let action = match shortcut {
            ShortcutAction::PlayPause if media.can_play_pause => Action::Toggle,
            ShortcutAction::Next if media.can_next => Action::Next,
            ShortcutAction::Previous if media.can_previous => Action::Previous,
            _ => return,
        };
        let command = Command {
            source_id: media.source_id.clone(),
            action,
        };
        if self.media_tx.send(command).is_err() {
            self.notify("Media controls unavailable. Restart DesktopUI and try again.".into());
        }
    }

    fn toggle_launcher(&mut self) {
        if !self.quick_open || self.page != Page::Launcher {
            self.open_page(Page::Launcher);
        } else {
            appearance::keep_topmost(self.hwnd);
        }
    }
    fn sync_replacement_controls(&mut self) {
        platform::notifications::set_emergency_enabled(
            self.settings.emergency_restore || self.settings.mode == Mode::Replacement,
        );
        platform::win_key::set_enabled(
            self.settings.windows_key_enabled()
                && !self.replacement_pending
                && !self.startup_restore_pending,
        );
        if let Err(e) = platform::taskbar::set_edge_suppression(
            self.settings.edge_suppression_enabled()
                && !self.replacement_pending
                && !self.startup_restore_pending,
        ) {
            self.notify(format!("Failed · Taskbar visibility: {e}"));
        }
    }
    fn retry_replacement(&mut self, ctx: &Context) {
        if !self.replacement_pending || self.settings.mode != Mode::Replacement {
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(250));
        if self.replacement_attempt_at.elapsed() < Duration::from_secs(3)
            || platform::taskbar::shell_handle().is_none()
        {
            return;
        }
        self.replacement_attempt_at = Instant::now();
        // Recovery may have been deferred because the logon task began
        // before Explorer. A failed attempt never changes saved preferences.
        let result = if self.shell_recovery {
            platform::taskbar::resume_replacement()
        } else {
            platform::taskbar::recover().and_then(|_| platform::taskbar::hide())
        };
        match result {
            Ok(()) => {
                self.shell_recovery = false;
                self.replacement_pending = false;
                self.startup_restore_pending = false;
                self.shell_handle = platform::taskbar::shell_handle();
                self.sync_replacement_controls();
                self.appbar_height = -1;
                self.appbar_monitor = None;
            }
            Err(e) => tracing::warn!("Waiting for taskbar replacement: {e}"),
        }
    }
    fn set_mode(&mut self, mode: Mode) -> bool {
        if self.safe_mode && mode == Mode::Replacement {
            self.notify("Failed · Replacement mode is disabled in safe mode.".into());
            return false;
        }
        if self.settings.mode == mode {
            return true;
        }
        if mode == Mode::Replacement
            && !self.confirm_system_change(
                "Replace the Windows taskbar",
                "DesktopUI will hide the native taskbar and may intercept the Windows key. Use Floating mode or the emergency restore shortcut to recover.",
            )
        {
            return false;
        }
        if mode == Mode::Replacement && platform::taskbar::shell_handle().is_none() {
            self.settings.mode = mode;
            self.replacement_pending = true;
            self.replacement_attempt_at = Instant::now();
            self.sync_replacement_controls();
            return true;
        }
        let result = if mode == Mode::Replacement {
            platform::taskbar::hide()
        } else {
            platform::appbar::unregister();
            self.appbar_height = -1;
            platform::taskbar::restore()
        };
        match result {
            Ok(()) => {
                self.settings.mode = mode;
                self.shell_recovery = false;
                self.replacement_pending = false;
                self.startup_restore_pending = false;
                self.sync_replacement_controls();
                self.appbar_height = -1;
                self.appbar_monitor = None;
                true
            }
            Err(e) => {
                self.notify(format!("Failed · Taskbar change: {e}"));
                if mode == Mode::Floating {
                    // Do not re-arm the guard while restoration is incomplete.
                    // Keep the ledger and retry only restoration in Floating.
                    self.settings.mode = Mode::Floating;
                    self.shell_recovery = false;
                    self.replacement_pending = false;
                    self.startup_restore_pending = true;
                    self.sync_replacement_controls();
                    return true;
                }
                false
            }
        }
    }
    fn request_radio(&mut self, bluetooth: bool, on: bool) {
        self.request_radio_for_window(bluetooth, on, self.hwnd);
    }
    fn request_radio_for_window(&mut self, bluetooth: bool, on: bool, owner: HWND) {
        let action = match (bluetooth, on) {
            (true, true) => "Turn on the Windows Bluetooth radio?",
            (true, false) => "Turn off Bluetooth? Connected devices may disconnect.",
            (false, true) => "Turn on the Windows Wi-Fi radio?",
            (false, false) => "Turn off Wi-Fi? Network access may be interrupted.",
        };
        if !shell::confirm_user_action(owner, "Change Windows connectivity", action) {
            return;
        }
        // RequestAccessAsync must start in a user-consent-capable UI context.
        appearance::set_interactive(owner, true);
        match platform::radios::request(bluetooth, on) {
            Ok(cmd) => {
                if self.radio_tx.try_send(cmd).is_err() {
                    self.notify("Radio worker unavailable. Open Windows settings.".into());
                }
            }
            Err(e) => self.notify(format!(
                "Radio access unavailable: {e}. Open Windows settings."
            )),
        }
        if owner == self.hwnd
            && !matches!(
                self.page,
                Page::Preferences | Page::Wifi | Page::Bluetooth | Page::Launcher
            )
        {
            appearance::set_interactive(self.hwnd, false);
        }
    }
    fn confirm_system_change(&self, title: &str, detail: &str) -> bool {
        // Prefer the actual foreground Settings window when it owns the action.
        // Keep the existing dock owner as a fallback (including menu actions).
        let foreground = appearance::foreground_window();
        let owner = appearance::owned_viewport("DesktopUI Settings")
            .filter(|hwnd| foreground == Some(hwnd.0 as isize))
            .unwrap_or(self.hwnd);
        shell::confirm_user_action(
            owner,
            title,
            &format!("{detail}\n\nAllow this Windows system change?"),
        )
    }

    fn allow_session_change(&mut self, audio: bool) -> bool {
        let consent = if audio {
            self.audio_consent
        } else {
            self.brightness_consent
        };
        if consent.allowed {
            return true;
        }
        if !consent.can_prompt(Instant::now()) {
            return false;
        }
        let (title, detail) = if audio {
            (
                "Change Windows audio",
                "Allow DesktopUI to adjust system volume and mute until DesktopUI closes?",
            )
        } else {
            (
                "Change display brightness",
                "Allow DesktopUI to adjust display brightness until DesktopUI closes?",
            )
        };
        let allowed = self.confirm_system_change(title, detail);
        if audio {
            self.audio_consent.record(allowed, Instant::now());
        } else {
            self.brightness_consent.record(allowed, Instant::now());
        }
        allowed
    }

    fn confirm_preference_restore(&self) -> bool {
        shell::confirm_user_action(self.hwnd,"Restore DesktopUI preferences",
            "Replace the current dock preferences with the selected profile? Protected actions will not be enabled automatically.")
    }

    fn remember_preference_change(&mut self, previous: Settings) {
        let names = crate::settings::changed_preference_names(&previous, &self.settings);
        if names.is_empty() {
            return;
        }
        if self.preference_history.len() >= 12 {
            self.preference_history.pop_front();
        }
        self.preference_history.push_back((previous, names));
    }

    fn revert_desktop_preview(&mut self, ctx: &Context) {
        let Some((previous, _)) = self.desktop_preview.take() else {
            return;
        };
        self.reverting_preview = true;
        self.control(Control::Apply(previous), ctx);
        self.reverting_preview = false;
        self.save_preferences();
        self.notify("Previous desktop layout restored.".into());
    }

    fn control(&mut self, cmd: Control, ctx: &Context) {
        match cmd {
            Control::ShowWelcome => {
                if !self.safe_mode && !self.whats_new_open { self.settings_open = false; self.welcome_open = true; }
            }
            Control::ShowWhatsNew => {
                if !self.safe_mode {
                    self.welcome_open = false;
                    self.whats_new_open = true;
                }
            }
            Control::RevokeSessionPermissions => {
                self.audio_consent = SessionConsent::default();
                self.brightness_consent = SessionConsent::default();
                self.notify("Session audio and brightness permissions cleared.".into());
            }
            Control::KeepDesktopPreview => {
                if let Some((previous, until)) = self.desktop_preview.take() {
                    if Instant::now() >= until {
                        self.desktop_preview = Some((previous, until));
                        self.revert_desktop_preview(ctx);
                        return;
                    }
                    self.remember_preference_change(previous);
                    if self.flush_preferences(false) {
                        self.notify("Desktop preview kept.".into());
                    }
                }
            }
            Control::RevertDesktopPreview => self.revert_desktop_preview(ctx),
            Control::UndoPreferenceChange => {
                if self.desktop_preview.is_none() && !self.safe_mode {
                    if let Some((previous, names)) = self.preference_history.pop_back() {
                        // Undo only preferences, never silently grant an integration.
                        let Some(next) = self.settings.undo_preference_keys(&previous, &names) else {
                            self.notify("Could not undo the preference edit.".into());
                            return;
                        };
                        self.reverting_preview = true;
                        self.control(Control::Apply(next), ctx);
                        self.reverting_preview = false;
                    }
                }
            }
            Control::ClearPreferenceHistory => self.preference_history.clear(),
            Control::TogglePresentation => {
                self.presentation = !self.presentation;
                self.previews.dismiss();
                self.frame_badges.clear();
                platform::topbar_appbar::unregister();
                self.notify(if self.presentation { "Presentation mode enabled for this session.".into() } else { "Presentation mode disabled.".into() });
                ctx.request_repaint();
            }
            Control::ToggleIntegrationPause => {
                if self.safe_mode { return; }
                if self.desktop_preview.is_some() { self.revert_desktop_preview(ctx); }
                if let Some(previous) = self.integration_pause.clone() {
                    let mut next = self.settings.clone();
                    next.mode = previous.mode;
                    next.hide_native_taskbar = previous.hide_native_taskbar;
                    next.avoid_window_overlap = previous.avoid_window_overlap;
                    next.intelligent_hide = previous.intelligent_hide;
                    next.top_bar_enabled = previous.top_bar_enabled;
                    next.shortcuts = previous.shortcuts;
                    next.window_placement_actions = previous.window_placement_actions;
                    next.startup_app_actions = previous.startup_app_actions;
                    next.stack_drop_copy = previous.stack_drop_copy;
                    next.file_drop_focus = previous.file_drop_focus;
                    next.show_notification_badges = previous.show_notification_badges;
                    // Resume is a new authorization, including when initiated from the tray.
                    if !self.confirm_system_change("Resume desktop integrations", "Restore the previously enabled desktop permissions?") { return; }
                    self.control(Control::Apply(next.clone()), ctx);
                    if self.settings.mode == next.mode && self.settings.top_bar_enabled == next.top_bar_enabled
                        && self.settings.shortcuts == next.shortcuts && self.settings.avoid_window_overlap == next.avoid_window_overlap
                        && self.settings.window_placement_actions == next.window_placement_actions {
                        self.integration_pause = None;
                    }
                } else {
                    let previous = self.settings.clone();
                    self.settings.shortcuts.enabled = false;
                    platform::win_key::set_shortcuts(self.settings.shortcuts);
                    self.settings.window_placement_actions = false;
                    self.settings.startup_app_actions = false;
                    self.settings.stack_drop_copy = false;
                    self.settings.file_drop_focus = false;
                    self.settings.show_notification_badges = false;
                    let _ = self.notification_tx.send(platform::notifications::Command::SetEnabled(false));
                    self.badge_history.clear();
                    self.frame_badges.clear();
                    self.audio_consent = SessionConsent::default();
                    self.brightness_consent = SessionConsent::default();
                    self.control(Control::Restore, ctx);
                    self.integration_pause = Some(previous);
                }
            }
            Control::ImportTaskbarPins => self.import_taskbar_pins(ctx),
            Control::RepairPinnedShortcuts => {
                if self.safe_mode || self.pin_repair_rx.is_some() { return; }
                let pins = self.settings.pinned.clone();
                let apps = self.launcher_apps.clone();
                let (tx, rx) = mpsc::sync_channel(1);
                self.pin_repair_rx = Some(rx);
                std::thread::spawn(move || { let _ = tx.send(launcher::repair_pins(&pins, &apps)); });
                self.notify("Checking pinned executable paths against the local app catalogue…".into());
            }
            Control::ClearIconCache => {
                platform::icons::request_clear();
                self.icons.clear();
                self.preview_art.clear();
                self.icon_order.clear();
                self.requested.clear();
                self.icon_digests.clear();
                self.icon_validated.clear();
                self.request_missing_dock_icons();
                self.notify("Icon cache cleanup queued. Icons will be rebuilt as needed.".into());
            }
            Control::ClearLocalActivity => {
                if self.desktop_preview.is_some() { self.revert_desktop_preview(ctx); }
                self.settings.recent_apps.clear();
                self.frequent_apps.clear();
                self.badge_history.clear();
                self.notification_tracker = Default::default();
                self.frame_badges.clear();
                self.last_badges.clear();
                self.preference_history.clear();
                self.cancel_file_search();
                platform::file_search::clear_cache();
                controls::clear_diagnostic_log();
                self.rebuild();
                self.save_preferences();
                self.notify("Local session activity cleared. Pins and backups were retained.".into());
            }
            Control::FindRollback => self.find_rollback(ctx),
            Control::RefreshCompatibility => {
                platform::compatibility::refresh();
                self.notify("Refreshing desktop compatibility scan…".into());
            }
            Control::BackupPreferences => {
                if !self.safe_mode {
                    match self.settings.manual_backup() { Ok(_) => self.notify("Success · Preferences backed up".into()), Err(e) => self.notify(format!("Failed · {e}")) }
                }
            }
            Control::RestoreManualBackup => {
                if !self.safe_mode && self.confirm_preference_restore() {
                    match self.settings.restore_manual_backup() {
                        Ok(next) => self.control(Control::Apply(next), ctx),
                        Err(error) => self.notify(format!("Failed · {error}")),
                    }
                }
            }
            Control::RestoreBackup => {
                if !self.safe_mode && self.confirm_preference_restore() {
                    match self.settings.restore_update_backup() { Ok(next) => self.control(Control::Apply(next),ctx), Err(e) => self.notify(format!("Failed · {e}")) }
                }
            }
            Control::RestoreRecoverySnapshot => {
                if self.safe_mode {
                    self.notify("Failed · Preferences are read-only in safe mode. Reopen after resolving the storage problem.".into());
                } else if self.confirm_preference_restore() {
                    match self.settings.restore_recovery_snapshot() {
                        Ok(next) => self.control(Control::Apply(next),ctx),
                        Err(e) => self.notify(format!("Failed · Recovery snapshot: {e}")),
                    }
                }
            }
            Control::ExportProfile => {
                if self.safe_mode {
                    self.notify("Failed · Preferences are read-only in safe mode.".into());
                    return;
                }
                match self.settings.export_profile() {Ok(p)=>self.notify(format!("Success · Exported {}",p.display())),Err(e)=>self.notify(format!("Failed · {e}"))}
            }
            Control::ImportProfile => {
                if self.safe_mode || !self.confirm_preference_restore() { return; }
                match self.settings.import_profile() {Ok(next)=>self.control(Control::Apply(next),ctx),Err(e)=>self.notify(format!("Failed · {e}"))}
            }
            Control::OpenStack(path)=>self.open_stack(path),
            Control::ClearBadge(key)=>{
                let apps:Vec<_>=self.notification_model.iter().filter(|it|matches!(it.kind,ItemKind::App|ItemKind::Recent)).map(|it|platform::notifications::AppIdentity{
                    key:&it.key,name:&it.name,app_ids:it.windows.iter().filter_map(|w|w.app_id.as_deref()).collect(),running:!it.windows.is_empty(),
                }).collect();
                self.notification_tracker.acknowledge(&key,None,&apps);
            }
            Control::ClearAllBadges=>{self.notification_tracker.clear_all();self.badge_history.clear();}
            Control::ActivateBadge(key)=>{
                if let Some(it)=self.notification_model.iter().find(|it|it.key==key) {
                    if let Some(w)=it.windows.first(){shell::activate_window(w);}
                    else if let Err(e)=launcher::launch(&it.path,&it.args){self.notify(e.to_string());}
                }
                self.close_panel();
            }
            Control::Volume(v) => {
                if self.audio.available && self.allow_session_change(true) {
                    if self.audio_tx.try_send(AudioCmd::SetLevel(v)).is_ok() { self.audio.level = v; }
                    else { self.notify("Audio worker busy; try again.".into()); }
                }
            }
            Control::Mute => {
                if self.audio.available && self.allow_session_change(true) {
                    if self.audio_tx.try_send(AudioCmd::ToggleMute).is_err() { self.notify("Audio worker busy; try again.".into()); }
                }
            }
            Control::Brightness(v) => {
                if self.brightness.is_some() && self.allow_session_change(false) {
                    if self.brightness_tx.try_send(BrightnessCmd::Set(self.settings.monitor, v)).is_ok() { self.brightness = Some(v); }
                    else { self.notify("Brightness worker busy; try again.".into()); }
                }
            }
            Control::ToggleNative(which) => {
                if self.safe_mode {
                    self.notify("Failed · Native quick toggles are disabled in safe mode.".into());
                } else if self.native_switches.pending.is_none()
                    && self.confirm_system_change(
                        "Change Windows quick setting",
                        &format!("Toggle {} in Windows? This may affect connectivity or display appearance.", which.label()),
                    )
                {
                    if self.native_switch_tx.try_send(which).is_ok() {
                        self.native_switches.pending = Some(which);
                        self.quick_acrylic.hide();
                    } else {
                        // Restart disconnected workers, not an already-running RPC.
                        let (tx, rx) = platform::native_quick::spawn(ctx.clone());
                        self.native_switch_tx = tx;
                        self.native_switch_rx = rx;
                        self.notify("Windows control worker restarted. Try again or open Windows Settings.".into());
                    }
                }
            }
            Control::Wifi(v) => self.request_radio(false, v),
            Control::Bluetooth(v) => self.request_radio(true, v),
            Control::View(page) => self.open_page(page),
            Control::WifiScan => self.scan_wifi(),
            Control::WifiConnect {
                network,
                password,
                auto,
            } => {
                if !self.wifi_list.busy
                    && self.confirm_system_change("Connect to Wi-Fi", "Windows will connect to this network and may save its profile.")
                {
                    self.wifi_list.busy = true;
                    if self
                        .wifi_tx
                        .try_send(wifi::Cmd::Connect {
                            network,
                            password,
                            auto,
                        })
                        .is_err()
                    {
                        self.wifi_list.busy = false;
                        self.wifi_list.message = Some("Wi-Fi worker unavailable.".into());
                    }
                }
            }
            Control::WifiForget { interface, profile } => {
                if !self.wifi_list.busy
                    && self.confirm_system_change("Forget Wi-Fi network", "Windows will remove this saved network profile. You may need its password to reconnect.")
                {
                    self.wifi_list.busy = true;
                    if self
                        .wifi_tx
                        .try_send(wifi::Cmd::Forget { interface, profile })
                        .is_err()
                    {
                        self.wifi_list.busy = false
                    }
                }
            }
            Control::WifiDisconnect(id) => {
                if !self.wifi_list.busy
                    && self.confirm_system_change("Disconnect Wi-Fi", "Network access may be interrupted.")
                {
                    self.wifi_list.busy = true;
                    if self.wifi_tx.try_send(wifi::Cmd::Disconnect(id)).is_err() {
                        self.wifi_list.busy = false;
                    }
                }
            }
            Control::BluetoothScan => self.scan_bluetooth(),
            Control::BluetoothPair(id) => {
                if !self.bluetooth_list.busy
                    && self.confirm_system_change("Pair Bluetooth device", "Windows will attempt to pair with this device.")
                {
                    self.bluetooth_list.busy = true;
                    if self.bluetooth_tx.try_send(bluetooth::Cmd::Pair(id)).is_err() {
                        self.bluetooth_list.busy = false;
                    }
                }
            }
            Control::BluetoothUnpair(id) => {
                if !self.bluetooth_list.busy
                    && self.confirm_system_change("Remove Bluetooth device", "Windows will remove this pairing. You may need to pair the device again.")
                {
                    self.bluetooth_list.busy = true;
                    if self.bluetooth_tx.try_send(bluetooth::Cmd::Unpair(id)).is_err() {
                        self.bluetooth_list.busy = false;
                    }
                }
            }
            Control::LauncherRefresh => self.refresh_launcher(),
            Control::LauncherLayout(layout) => {
                if !self.safe_mode && !self.settings.lock_dock_layout {
                    self.settings.launcher_layout = layout;
                    self.queue_preference_save();
                }
            }
            Control::PowerMenu => self.show_power_menu(ctx),
            Control::PowerAction(action) => self.execute_power_action(ctx, action),
            Control::SearchFiles { query, refresh } => {
                let query: String = query.trim().chars().take(256).collect();
                if !self.settings.personal_file_search || query.chars().count() < 2 {
                    self.cancel_file_search();
                    return;
                }
                if !refresh
                    && self.file_search.query == query
                    && (!self.file_search.busy || !query.is_empty())
                {
                    return;
                }
                platform::file_search::cancel();
                self.file_search_id = self.file_search_id.wrapping_add(1);
                self.file_search_at = Instant::now();
                self.file_search = FileSearchResult {
                    request: self.file_search_id,
                    query: query.clone(),
                    busy: !query.is_empty(),
                    ..Default::default()
                };
                // Keep just the newest request if the worker is saturated.
                let refresh = refresh || self.pending_file_search.as_ref().is_some_and(|req| req.refresh);
                self.pending_file_search = (!query.is_empty()).then_some(platform::file_search::Request {
                    id: self.file_search_id,
                    query,
                    refresh,
                    epoch: platform::file_search::epoch(),
                });
                self.flush_file_search(ctx);
            }
            Control::PinApp { name, target, args } => {
                self.pin(name, target, args);
            }
            Control::UnpinApp(target) => self.unpin_key(&key_of(&target)),
            Control::ShowInFolder(target) => {
                self.close_panel();
                shell::show_in_folder(&target);
            }
            Control::Launch { target, args } => {
                if self.page == Page::Launcher {
                    // Release the topmost fullscreen surface before activation.
                    // Do not restore the old foreground over the selected app.
                    self.launcher_previous_foreground = None;
                    appearance::lower_launcher(self.hwnd);
                    ctx.request_repaint();
                    let key = key_of(&target);
                    let running = self.items.iter()
                        .find(|item| item.key == key && item.args == args)
                        .and_then(|item| item.windows.iter()
                            .find(|window| window.hwnd == self.snapshot.foreground)
                            .or_else(|| item.windows.first()))
                        .cloned();
                    if let Some(window) = running {
                        std::thread::spawn(move || shell::activate_window(&window));
                        return;
                    }
                    // Shell resolution and activation may block. Use a separate STA
                    // so the dock and launcher continue processing input.
                    let tx = self.bus_tx.clone();
                    let repaint = ctx.clone();
                    if let Err(err) = std::thread::Builder::new().name("launcher-activate".into()).spawn(move || {
                        use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
                        let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                        let result = if initialized.is_ok() {
                            let result = launcher::launch(&target, &args);
                            unsafe { CoUninitialize(); }
                            result
                        } else {
                            Err(anyhow::anyhow!("Windows shell initialization failed: {initialized:?}"))
                        };
                        if let Err(err) = result {
                            let _ = tx.send(Event::Notice(format!("Failed · {err}. Refresh the launcher or repair pinned shortcuts in Privacy & Safety.")));
                        }
                        repaint.request_repaint();
                    }) {
                        self.notify(format!("Could not start application launch worker: {err}"));
                    }
                } else {
                    match launcher::launch(&target, &args) {
                        Ok(()) => self.close_panel(),
                        Err(e) => self.notify(format!("Failed · {e}. Refresh the launcher or repair pinned shortcuts in Privacy & Safety.")),
                    }
                }
            },
            Control::RequestIcon(path) => self.request_icon(path),
            Control::Uri(uri) => {
                self.close_panel();
                shell::open_uri(uri);
            }
            Control::IdentifyDisplays => {
                self.refresh_monitor_selection();
                self.identify_until = Some(Instant::now() + Duration::from_secs(4));
                ctx.request_repaint();
            }
            Control::RefreshDisplays => {
                self.refresh_monitor_selection();
                ctx.request_repaint();
            }
            Control::RetryUpdate => self.retry_update(),
            Control::CheckUpdates => self.check_updates(),
            Control::InstallUpdate => self.install_update(),
            Control::CancelUpdate => {
                if matches!(self.update, UpdateStatus::Downloading { .. }) {
                    self.cancel_update.store(true, Ordering::Release);
                    self.update = UpdateStatus::Cancelling;
                }
            }
            Control::Settings => self.open_panel(true),
            Control::Quick => self.open_panel(false),
            Control::DismissPanel => self.close_panel(),
            Control::Quit => ctx.send_viewport_cmd(ViewportCommand::Close),
            Control::Startup(v) => {
                if self.startup_change.is_some() {
                    self.notify("Startup preference is being updated. Please wait.".into());
                    return;
                }
                if v == self.startup || !self.confirm_system_change(
                    "Change Windows startup",
                    if v { "Register DesktopUI to launch when you sign in." }
                    else { "Remove DesktopUI's Windows sign-in startup registration." },
                ) {
                    return;
                }
                let (tx, rx) = mpsc::channel();
                let repaint = ctx.clone();
                match std::thread::Builder::new().name("desktopui-startup-setting".into()).spawn(move || {
                    let result = platform::autostart::set(v).map_err(|e| e.to_string());
                    let _ = tx.send(result);
                    repaint.request_repaint();
                }) {
                    Ok(_) => {
                        self.startup_change = Some(rx);
                        self.notify("Updating startup preference…".into());
                    }
                    Err(e) => self.notify(format!("Failed · Startup worker: {e}")),
                }
            }
            Control::NotificationAccess => {
                if !self.confirm_system_change(
                    "Windows notification access",
                    "DesktopUI will ask Windows for permission to read notification identifiers and application names for badges.",
                ) {
                    return;
                }
                match platform::notifications::request_permission() {
                    Ok(command) => {
                        if self.notification_tx.send(command).is_err() {
                            self.notify("Failed · Notification listener unavailable".into());
                        }
                    }
                    Err(_) => self.notify("Failed · This Windows installation or package cannot access toast counts. Attention badges still work.".into()),
                }
            }
            Control::Apply(mut updated) => {
                if self.desktop_preview.is_some() && !self.reverting_preview {
                    self.notify("Keep or revert the current desktop preview first.".into());
                    return;
                }
                let previous = self.settings.clone();
                self.notice = None;
                updated.ensure_dock_fit();
                updated.normalize_dock_options();
                if self.safe_mode {
                    updated.apply_safe_mode();
                }
                if self.update.busy() { updated.beta_updates = self.settings.beta_updates; }
                let channel_changed = updated.beta_updates != self.settings.beta_updates;
                // A preference edit or imported profile cannot fabricate check history.
                updated.last_update_check = if channel_changed { String::new() } else { self.settings.last_update_check.clone() };
                if updated.intelligent_hide { updated.avoid_window_overlap = false; }
                if !self.reverting_preview && desktop_change_needs_confirmation(&self.settings, &updated)
                    && !self.confirm_system_change(
                        "Change desktop integration",
                        "These preferences can change Windows work areas, taskbar visibility, TopBar integration, global shortcuts or automatic window placement.",
                    )
                {
                    return;
                }
                let preview = !self.safe_mode && !self.reverting_preview && self.settings_open
                    && !(previous.mode == Mode::Replacement && updated.mode == Mode::Floating)
                    && !(previous.top_bar_enabled && !updated.top_bar_enabled)
                    && !(previous.avoid_window_overlap && !updated.avoid_window_overlap)
                    && !(previous.personal_file_search && !updated.personal_file_search)
                    && ((previous.mode != updated.mode && updated.mode == Mode::Replacement)
                        || (!previous.avoid_window_overlap && updated.avoid_window_overlap)
                        || (!previous.top_bar_enabled && updated.top_bar_enabled)
                        || previous.monitor != updated.monitor || previous.dock_edge != updated.dock_edge);
                if preview {
                    // Keep the last committed profile on disk even if the process crashes.
                    if let Err(error) = self.writer.flush(previous.clone()) {
                        self.notify(format!("Failed · Cannot protect previous layout: {error}"));
                        return;
                    }
                }
                if updated.mode != self.settings.mode && !self.set_mode(updated.mode) {
                    return;
                }
                let reservation_changed = updated.monitor != self.settings.monitor
                    || updated.avoid_window_overlap != self.settings.avoid_window_overlap
                    || updated.dock_edge != self.settings.dock_edge;
                if updated.monitor != self.settings.monitor {
                    Self::remember_profile(&mut self.settings);
                    updated.display_profiles=self.settings.display_profiles.clone();
                    updated.monitor_device = self.monitors.get(updated.monitor).map(|m| m.identity()).unwrap_or_default();
                    Self::restore_profile(&mut updated);
                }
                Self::remember_profile(&mut updated);
                if reservation_changed { self.release_work_area(); }
                let rebuild = updated.dock_display_count != self.settings.dock_display_count
                    || updated.per_display_windows != self.settings.per_display_windows
                    || updated.recent_app_limit != self.settings.recent_app_limit
                    || updated.current_desktop_only != self.settings.current_desktop_only
                    || updated.app_rules != self.settings.app_rules
                    || updated.show_frequent_apps != self.settings.show_frequent_apps
                    || updated.task_view_action != self.settings.task_view_action
                    || updated.downloads_stack != self.settings.downloads_stack
                    || updated.minimized_window_limit != self.settings.minimized_window_limit
                    || updated.remember_running_order != self.settings.remember_running_order
                    || updated.remembered_running_order != self.settings.remembered_running_order
                    || updated.temporary_pins_enabled != self.settings.temporary_pins_enabled
                    || updated.monitor != self.settings.monitor
                    || updated.pinned != self.settings.pinned || updated.show_running != self.settings.show_running || updated.show_recent_apps != self.settings.show_recent_apps || updated.folder_stacks != self.settings.folder_stacks || updated.show_recycle_bin != self.settings.show_recycle_bin || updated.show_minimized_windows != self.settings.show_minimized_windows || updated.task_view_button != self.settings.task_view_button || updated.recent_apps != self.settings.recent_apps;
                let theme_changed = updated.theme != self.settings.theme;
                if updated.monitor != self.settings.monitor || updated.dock_edge != self.settings.dock_edge {
                    self.close_panel();
                    self.previews.dismiss();
                    self.popup_x = None; self.panel_offset = Vec2::ZERO;
                    self.popup_dock = None;
                }
                let integration_changed =
                    updated.hide_native_taskbar != self.settings.hide_native_taskbar;
                let monitor_changed = updated.monitor != self.settings.monitor;
                if updated.show_notification_badges != self.settings.show_notification_badges {
                    let _ = self.notification_tx.send(platform::notifications::Command::SetEnabled(updated.show_notification_badges));
                    if !updated.show_notification_badges { self.notification_tracker = Default::default(); self.badge_history.clear(); self.last_badges.clear(); self.frame_badges.clear(); }
                }
                if updated.show_recycle_bin != self.settings.show_recycle_bin {
                    let _=self.extras_tx.send(platform::dock_extras::Command::Recycle(updated.show_recycle_bin));
                }
                if !updated.show_recent_apps {updated.recent_apps.clear();}
                platform::notifications::set_emergency_enabled(updated.emergency_restore || updated.mode == Mode::Replacement);
                let inspect=updated.folder_stacks && (!self.settings.folder_stacks || updated.pinned!=self.settings.pinned);
                updated.shortcuts.validate();
                if updated.shortcuts != self.settings.shortcuts {
                    platform::win_key::set_shortcuts(updated.shortcuts);
                }
                if !updated.show_frequent_apps { self.frequent_apps.clear(); }
                if !updated.temporary_pins_enabled { self.temporary_pins.clear(); }
                if !updated.undo_unpin { self.last_unpin = None; }
                if !updated.remember_running_order { updated.remembered_running_order.clear(); }
                if updated.lock_dock_layout {
                    self.dragging=None; self.dock_drag=None; self.resize_drag=None;
                }
                if !updated.personal_file_search && self.settings.personal_file_search {
                    self.cancel_file_search();
                    platform::file_search::clear_cache();
                }
                self.settings = updated;
                platform::health_monitor::allow_exit(self.settings.exit_on_unresponsive && !self.safe_mode);
                if !self.settings.suspend_inactive_displays {
                    self.activity.reset(Instant::now());
                }
                if preview {
                    self.desktop_preview = Some((previous, Instant::now() + Duration::from_secs(20)));
                    self.save_at = None;
                    self.save_notice = false;
                    self.settings_focus = true;
                    self.settings_open = true;
                    self.settings_tab = controls::SettingsTab::Privacy;
                } else if !self.reverting_preview && !self.safe_mode {
                    self.remember_preference_change(previous);
                }
                self.seed_extra_profiles();
                controls::set_diagnostic_logging(self.settings.diagnostic_logging);
                platform::set_resource_mode(self.settings.low_resource_mode || self.settings.performance_profile.constrained() || self.activity.user_idle, self.quick_open);
                if reservation_changed || !self.settings.intelligent_hide {
                    self.background_overlap = false;
                    self.last_overlap_scan = Instant::now().checked_sub(Duration::from_secs(1)).unwrap_or_else(Instant::now);
                }
                if channel_changed {
                    self.retry_release = None;
                    self.update = if REPO.is_empty() { UpdateStatus::Unconfigured } else { UpdateStatus::Idle };
                    self.update_at = Instant::now();
                }
                if inspect {self.inspect_pins();}
                if monitor_changed {
                    self.brightness = None;
                    let _ = self
                        .brightness_tx
                        .try_send(BrightnessCmd::Refresh(self.settings.monitor));
                }
                // Appearance sliders must not reconfigure taskbar or recovery
                // state. Mode changes are already handled by set_mode().
                if integration_changed {
                    self.sync_replacement_controls();
                }
                if theme_changed {
                    self.apply_theme(ctx);
                }
                if rebuild {
                    self.rebuild();
                }
                // Position/work-area changes must not wait for the disk-save debounce.
                self.sync_work_area();
                if !self.safe_mode && self.desktop_preview.is_none() {self.save_at = Some(Instant::now()); self.save_notice = true;}
                else if self.safe_mode {self.notify("Safe mode · Changes are temporary".into());}
                ctx.request_repaint();
            }
            Control::Restore => {
                self.integration_pause = None;
                self.desktop_preview = None;
                self.settings.top_bar_enabled = false;
                self.settings.mode = Mode::Floating;
                self.settings.hide_native_taskbar = false;
                self.replacement_pending = false;
                self.shell_recovery = false;
                self.sync_replacement_controls();
                platform::topbar_appbar::unregister();
                self.settings.avoid_window_overlap=false; self.settings.intelligent_hide=false;
                self.release_work_area();
                platform::appbar::unregister();
                self.appbar_height = -1;
                self.appbar_monitor = None;
                match platform::taskbar::restore() {
                    Ok(()) => {
                        self.settings.mode = Mode::Floating;
                        self.shell_recovery = false;
                        self.replacement_pending = false;
                        self.startup_restore_pending = false;
                        self.sync_replacement_controls();
                        let saved = self.flush_preferences(false);
                        self.notify(if saved { "Original Windows taskbar state restored.".into() } else { "Windows taskbar restored. Floating preference is pending or protected.".into() });
                    }
                    Err(e) => {
                        self.startup_restore_pending = true;
                        self.save_preferences();
                        self.notify(format!("Could not restore Windows taskbar: {e}. Floating mode will retry restoration."));
                    },
                }
            }
            Control::Refresh => {
                self.refresh_controls();
                self.notify("Refreshing Windows system status".into());
            }
            Control::Shortcut(keys) => {
                self.close_panel();
                if !shell::shortcut(keys) {
                    self.notify("Windows shortcut could not be sent.".into());
                }
            }
        }
    }

    /// Whether windows may glide into and out of their dock icons.
    fn window_motion_allowed(&self) -> bool {
        self.settings.minimize_feedback
            && self.animation_enabled()
            && self.settings.animation_profile.expressive()
            && self.last_place.2 > 0
    }

    /// Glide a window's picture into its icon, or out of it when `opening`.
    /// Returns false when there is nothing to show.
    fn begin_window_motion(
        &mut self,
        window: isize,
        icon: Rect,
        scale: f32,
        opening: bool,
    ) -> bool {
        if !self.window_motion_allowed() || !icon.is_positive() {
            return false;
        }
        let icon = windows::Win32::Foundation::RECT {
            left: self.last_place.0 + (icon.left() * scale).round() as i32,
            top: self.last_place.1 + (icon.top() * scale).round() as i32,
            right: self.last_place.0 + (icon.right() * scale).round() as i32,
            bottom: self.last_place.1 + (icon.bottom() * scale).round() as i32,
        };
        let seen = appearance::window_bounds(HWND(window as *mut c_void), self.hwnd)
            .map(|(r, _)| r)
            .or_else(|| self.last_front.filter(|f| f.0 == window).map(|f| f.1));
        let seconds = if opening { 0.34 } else { 0.42 }
            / (self.settings.animation_speed * self.settings.animation_profile.speed()).max(0.5);
        self.window_motion
            .begin(window, seen, icon, opening, seconds)
    }

    /// Minimize a window into its icon, with Windows' own effect as fallback.
    fn minimize_into(&mut self, window: &AppWindow, icon: Rect, scale: f32) -> bool {
        let glides = !window.minimized
            && shell::window_matches(window)
            && self.begin_window_motion(window.hwnd, icon, scale, false);
        if glides {
            shell::minimize_window_plainly(window);
        } else {
            shell::minimize_window(window);
        }
        glides
    }

    /// Bring a window forward; a minimized one first glides out of its icon.
    fn activate_from(&mut self, window: &AppWindow, icon: Rect, scale: f32) {
        self.finish_restore();
        if window.minimized
            && shell::window_matches(window)
            && self.begin_window_motion(window.hwnd, icon, scale, true)
        {
            self.restoring = Some(window.clone());
        } else {
            shell::activate_window(window);
        }
    }

    /// Show the real window that a finished (or cancelled) glide stands for.
    fn finish_restore(&mut self) {
        if let Some(window) = self.restoring.take() {
            shell::activate_window_plainly(&window);
        }
    }

    /// Glide windows that were minimized by something other than the dock.
    fn follow_minimized(&mut self, lay: &DockLayout, scale: f32) {
        for window in std::mem::take(&mut self.newly_minimized) {
            if self.window_motion.flying(window) {
                continue;
            }
            let icon = self
                .items
                .iter()
                .zip(&lay.items)
                .find(|(it, _)| it.windows.iter().any(|w| w.hwnd == window))
                .map(|(_, slot)| slot.rect)
                .or_else(|| {
                    (appearance::owned_viewport("DesktopUI Settings")?.0 as isize == window)
                        .then_some(lay.settings_app)
                });
            if let Some(icon) = icon {
                self.begin_window_motion(window, icon, scale, false);
            }
        }
    }

    // ----- actions -----
    fn handle(&mut self, a: Action, ctx: &Context, lay: &DockLayout) {
        if self.settings.lock_dock_layout
            && matches!(
                &a,
                Action::Drag(..)
                    | Action::DragEnd(..)
                    | Action::MoveDock(..)
                    | Action::ResizeDock(..)
            )
        {
            self.dragging = None;
            self.dock_drag = None;
            self.resize_drag = None;
            return;
        }
        if !matches!(&a, Action::Click(_)) {
            self.previews.dismiss();
        }
        match a {
            Action::DoubleClick(i) => {
                if let Some(it) = self.items.get(i) {
                    let windows = it.windows.clone();
                    let key = it.key.clone();
                    let icon = lay.items.get(i).map_or(Rect::NOTHING, |slot| slot.rect);
                    let mut glides = false;
                    for w in &windows {
                        glides |= self.minimize_into(w, icon, ctx.pixels_per_point());
                    }
                    if !glides
                        && self.settings.minimize_feedback
                        && self.animation_enabled()
                        && self.settings.animation_profile.expressive()
                    {
                        self.minimizing.insert(key, Instant::now());
                    }
                }
            }
            Action::Click(i) => {
                if self.quick_open && self.page == Page::Launcher {
                    if let Some(it) = self.items.get(i) {
                        if matches!(
                            it.kind,
                            ItemKind::App | ItemKind::Recent | ItemKind::Minimized
                        ) {
                            let target = it.path.clone();
                            let args = it.args.clone();
                            self.control(Control::Launch { target, args }, ctx);
                            return;
                        }
                    }
                } else {
                    self.close_panel();
                }
                let Some(it) = self.items.get(i) else { return };
                match it.kind {
                    ItemKind::TaskView => {
                        let _ = shell::shortcut(if self.settings.task_view_action == 1 {
                            &[0x5b, 0x44]
                        } else {
                            &[0x5b, 0x09]
                        });
                        return;
                    }
                    ItemKind::Recycle => {
                        shell::open_uri("shell:RecycleBinFolder");
                        return;
                    }
                    ItemKind::Folder => {
                        let path = it.path.clone();
                        self.open_stack(path);
                        return;
                    }
                    ItemKind::Minimized => {
                        if let Some(w) = it.windows.first().cloned() {
                            let icon = lay.items.get(i).map_or(Rect::NOTHING, |slot| slot.rect);
                            self.activate_from(&w, icon, ctx.pixels_per_point());
                        }
                        return;
                    }
                    _ => {}
                }
                let click_action = self
                    .settings
                    .app_rule(&it.path)
                    .map_or(0, |r| r.click_action);
                if matches!(it.kind, ItemKind::App | ItemKind::Recent) {
                    if click_action == 2 {
                        match launcher::launch(&it.path, &it.args) {
                            Ok(()) => {
                                self.launching.insert(it.key.clone(), Instant::now());
                            }
                            Err(e) => self.notify(e.to_string()),
                        }
                        return;
                    }
                    if click_action == 1 && !it.windows.is_empty() {
                        Self::cycle_windows(&it.windows, self.snapshot.foreground, true);
                        return;
                    }
                }
                match it.windows.len() {
                    0 => {
                        self.previews.dismiss();
                        match launcher::launch(&it.path, &it.args) {
                            Ok(()) => {
                                self.launching.insert(it.key.clone(), Instant::now());
                            }
                            Err(e) => self.notify(e.to_string()),
                        }
                    }
                    1 => {
                        self.previews.dismiss();
                        let window = it.windows[0].clone();
                        let key = it.key.clone();
                        let icon = lay.items.get(i).map_or(Rect::NOTHING, |slot| slot.rect);
                        if window.hwnd == self.snapshot.foreground && !window.minimized {
                            let glides = self.minimize_into(&window, icon, ctx.pixels_per_point());
                            if !glides
                                && self.settings.minimize_feedback
                                && self.animation_enabled()
                                && self.settings.animation_profile.expressive()
                            {
                                self.minimizing.insert(key, Instant::now());
                            }
                        } else {
                            self.activate_from(&window, icon, ctx.pixels_per_point())
                        }
                    }
                    _ if self.settings.application_overview => {
                        if self.settings.live_previews
                            && !self.settings.low_resource_mode
                            && !self.gaming_active
                        {
                            self.previews.request(&it.key);
                        } else {
                            let choices: Vec<_> = it
                                .windows
                                .iter()
                                .map(|w| (w.title.clone(), w.clone()))
                                .collect();
                            if let Some(window) = menu::popup(self.hwnd, &choices) {
                                shell::activate_window(&window);
                            }
                        }
                    }
                    _ => shell::activate_window(&it.windows[0]),
                }
            }
            Action::MiddleClick(i) => {
                if self.quick_open && self.page == Page::Launcher {
                    if let Some(it) = self.items.get(i) {
                        if matches!(it.kind, ItemKind::App | ItemKind::Recent) {
                            let target = it.path.clone();
                            let args = it.args.clone();
                            self.control(Control::Launch { target, args }, ctx);
                        }
                    }
                    return;
                }
                if let Some(it) = self
                    .items
                    .get(i)
                    .filter(|it| matches!(it.kind, ItemKind::App | ItemKind::Recent))
                {
                    match launcher::launch(&it.path, &it.args) {
                        Ok(()) => {
                            self.launching.insert(it.key.clone(), Instant::now());
                        }
                        Err(e) => self.notify(e.to_string()),
                    }
                }
            }
            Action::ContextItem(i) => self.item_menu(i, ctx.pixels_per_point()),
            Action::ContextDock => self.dock_menu(ctx),
            Action::ToggleQuick => {
                if self.quick_open && self.page == Page::Quick {
                    self.close_panel();
                } else {
                    self.open_panel(false);
                }
            }
            Action::Control(cmd) => self.control(cmd, ctx),
            Action::MoveMediaToTopbar => self.change_media_location(ctx, true),
            Action::PictureInPicture => self.request_picture_in_picture(ctx),
            Action::OpenMediaSource(source_id) => {
                // Only act on the source represented by the clicked artwork.
                if self
                    .media
                    .as_ref()
                    .is_some_and(|m| m.source_id == source_id)
                {
                    self.open_media_source(ctx, MediaOpenOrigin::Dock);
                }
            }
            Action::Media(command) => {
                let _ = self.media_tx.send(command);
            }
            Action::Widgets => {
                self.close_panel();
                if !shell::shortcut(&[0x5b, 0x57]) {
                    self.notify("Could not open Windows Widgets.".into());
                }
            }
            Action::Notifications => {
                if !self.settings.custom_notification_center {
                    let _ = shell::shortcut(&[0x5b, 0x4e]);
                    return;
                }
                if self.quick_open && self.page == Page::Notifications {
                    self.close_panel();
                } else {
                    self.open_page(Page::Notifications);
                }
            }
            Action::Start => {
                self.close_panel();
                // A Windows-key tap that the Replacement mode hook lets through.
                if !shell::shortcut(&[0x5b]) {
                    self.notify("Could not open the Windows Start menu.".into());
                }
            }
            Action::Launcher => self.toggle_launcher(),
            Action::SettingsApp => {
                self.open_panel(true);
            }
            Action::ResizeDock(start, end) => {
                if let Some((x, y)) = appearance::cursor_position() {
                    if start || self.resize_drag.is_none() {
                        self.close_panel();
                        self.resize_drag =
                            Some((x, y, self.settings.icon_size, self.settings.dock_size));
                    }
                    if let Some((start_x, start_y, initial, depth)) = self.resize_drag {
                        let scale = ctx.pixels_per_point().max(0.5);
                        let delta = match self.settings.dock_edge {
                            DockEdge::Bottom => (start_y - y) as f32,
                            DockEdge::Top => (y - start_y) as f32,
                            DockEdge::Left => (x - start_x) as f32,
                            DockEdge::Right => (start_x - x) as f32,
                        } / scale;
                        self.settings.icon_size =
                            crate::dock_features::resized_icon(initial, delta);
                        self.settings.dock_size =
                            (depth + self.settings.icon_size - initial).clamp(32.0, 99.0);
                        self.settings.ensure_dock_fit();
                    }
                }
                if end {
                    self.resize_drag = None;
                    self.sync_work_area();
                    self.save_preferences();
                }
                ctx.request_repaint();
            }
            Action::MoveDock(pt, start, end) => {
                let ppp = ctx.pixels_per_point();
                if start || self.dock_drag.is_none() {
                    let logical = self.drag_pointer(pt, ppp);
                    self.close_panel();
                    self.panel_offset = Vec2::ZERO;
                    self.dock_drag = Some((logical - lay.panel.center()) * ppp);
                    self.hover = Spring::at(0.);
                    self.release_work_area();
                }
                self.move_dock_from_cursor(pt, lay, ppp, end);
                ctx.request_repaint();
            }
            Action::Drag(i, pt) => {
                let pt = self.drag_pointer(pt, ctx.pixels_per_point());
                let Some(key) = self
                    .dragging
                    .clone()
                    .or_else(|| self.items.get(i).map(|i| i.key.clone()))
                else {
                    return;
                };
                self.dragging = Some(key.clone());
                if self.settings.drag_to_remove
                    && crate::dock_features::removal_distance(
                        lay.panel,
                        self.settings.dock_edge,
                        pt,
                    ) >= self.base() * self.settings.drag_remove_distance
                {
                    return;
                }
                self.mag_x = if self.settings.dock_edge.vertical() {
                    pt.y - lay.screen.top()
                } else {
                    pt.x - lay.screen.left()
                };
                let Some(cur) = self
                    .settings
                    .pinned
                    .iter()
                    .position(|p| key_of(&p.path) == key)
                else {
                    return;
                };
                let target = self
                    .last_centers
                    .iter()
                    .filter(|(k, c)| {
                        *k != key
                            && *c
                                < if self.settings.dock_edge.vertical() {
                                    pt.y
                                } else {
                                    pt.x
                                }
                            && self.settings.pinned.iter().any(|p| key_of(&p.path) == *k)
                    })
                    .count();
                if target != cur {
                    let p = self.settings.pinned.remove(cur);
                    self.settings
                        .pinned
                        .insert(target.min(self.settings.pinned.len()), p);
                    self.rebuild();
                }
            }
            Action::DragEnd(i, pt) => {
                let pt = self.drag_pointer(pt, ctx.pixels_per_point());
                let key = self
                    .dragging
                    .take()
                    .or_else(|| self.items.get(i).map(|i| i.key.clone()));
                if let Some(key) = key {
                    let distance = crate::dock_features::removal_distance(
                        lay.panel,
                        self.settings.dock_edge,
                        pt,
                    );
                    if self.settings.drag_to_remove
                        && distance > self.settings.icon_size * self.settings.drag_remove_distance
                    {
                        self.unpin_key(&key);
                    }
                }
                self.save_preferences();
            }
        }
    }

    fn show_power_menu(&mut self, ctx: &Context) {
        use menu::Glyph;
        use platform::power::PowerAction;

        let entries: Vec<_> = PowerAction::ALL
            .into_iter()
            .map(|action| {
                let glyph = match action {
                    PowerAction::Lock => Glyph::Lock,
                    PowerAction::Sleep => Glyph::Sleep,
                    PowerAction::Shutdown => Glyph::Power,
                    PowerAction::Restart => Glyph::Restart,
                    PowerAction::SignOut => Glyph::SignOut,
                };
                (action.label().to_owned(), action, glyph)
            })
            .collect();
        platform::clickaway::set_active(false);
        let choice = menu::modern_popup(self.hwnd, &entries, self.light, ctx.pixels_per_point());
        let Some(action) = choice else {
            platform::clickaway::set_active(self.quick_open);
            return;
        };
        self.execute_power_action(ctx, action);
    }

    fn execute_power_action(&mut self, ctx: &Context, action: platform::power::PowerAction) {
        use platform::power::PowerAction;
        if matches!(
            action,
            PowerAction::Shutdown | PowerAction::Restart | PowerAction::SignOut
        ) {
            let message = format!("{} Windows? Save any open work first. Windows will request a normal, non-forced transition.",action.label());
            let confirmed = shell::confirm_user_action(self.hwnd, "Confirm power action", &message);
            if !confirmed {
                return;
            }
        }
        self.flush_preferences(false);
        self.close_panel();
        // Power transitions may block (sleep can return only after resume).
        // Keep the dock responsive and surface denied actions to the user.
        let tx = self.bus_tx.clone();
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            if let Err(err) = action.execute() {
                let message = format!("{} failed: {err}", action.label());
                let _ = tx.send(Event::Notice(message.clone()));
                repaint.request_repaint();
                // The launcher is now closed. Report an explicit failure even
                // if the user doesn't immediately reopen a dock panel.
                use windows::{
                    core::{w, PCWSTR},
                    Win32::UI::WindowsAndMessaging::{
                        MessageBoxW, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND,
                    },
                };
                let message = platform::wide(&message);
                unsafe {
                    let _ = MessageBoxW(
                        None,
                        PCWSTR(message.as_ptr()),
                        w!("DesktopUI power options"),
                        MB_OK | MB_ICONWARNING | MB_SETFOREGROUND,
                    );
                }
            }
        });
    }

    fn item_menu(&mut self, i: usize, scale: f32) {
        use menu::Glyph;
        let Some(it) = self.items.get(i) else { return };
        if it.kind == ItemKind::Recycle {
            // DesktopUI never permanently deletes personal files. Explorer
            // owns all deletion and Recycle Bin management.
            let entries = vec![("Manage Recycle Bin in Windows".to_owned(), ItemMenu::Launch)];
            if matches!(menu::popup(self.hwnd, &entries), Some(ItemMenu::Launch)) {
                shell::open_uri("shell:RecycleBinFolder");
            }
            return;
        }
        if it.kind == ItemKind::TaskView {
            if self.settings.workspace_menu {
                self.workspace_popup(self.hwnd);
            } else {
                let _ = shell::shortcut(if self.settings.task_view_action == 1 {
                    &[0x5b, 0x44]
                } else {
                    &[0x5b, 0x09]
                });
            }
            return;
        }
        if it.kind == ItemKind::Minimized {
            if let Some(w) = it.windows.first() {
                shell::activate_window(w);
            }
            return;
        }
        let (path, args, pinned, key, name) = (
            it.path.clone(),
            it.args.clone(),
            it.pinned,
            it.key.clone(),
            it.name.clone(),
        );
        let wins = it.windows.clone();
        let folder = it.kind == ItemKind::Folder;
        let mut e: Vec<(String, ItemMenu, Glyph)> = vec![];
        for w in wins.iter().take(8) {
            e.push((
                w.title.chars().take(52).collect(),
                ItemMenu::Activate(w.hwnd),
                Glyph::Window,
            ));
        }
        if !wins.is_empty() {
            e.push(("-".into(), ItemMenu::None, Glyph::Separator));
        }
        e.push((
            if wins.is_empty() {
                "Open".into()
            } else {
                "New window".into()
            },
            ItemMenu::Launch,
            Glyph::Open,
        ));
        if !folder {
            e.push((
                "Run as administrator…".into(),
                ItemMenu::LaunchElevated,
                Glyph::Shield,
            ));
            e.push((
                if self.settings.muted_apps.contains(&key) {
                    "Unmute dock notifications".into()
                } else {
                    "Mute dock notifications".into()
                },
                ItemMenu::MuteNotifications,
                Glyph::Info,
            ));
        }
        if !folder && self.settings.recent_jump_lists && !self.safe_mode {
            e.push((
                "Recent documents…".into(),
                ItemMenu::RecentDestinations,
                Glyph::Folder,
            ));
        }
        e.push((
            if pinned {
                "Unpin from dock".into()
            } else {
                "Pin to dock".into()
            },
            ItemMenu::TogglePin,
            if pinned { Glyph::Unpin } else { Glyph::Pin },
        ));
        if !pinned && !folder && self.settings.temporary_pins_enabled {
            e.push((
                "Pin for this session".into(),
                ItemMenu::TemporaryPin,
                Glyph::Pin,
            ));
        } else if pinned && self.temporary_pins.iter().any(|p| key_of(&p.path) == key) {
            e.push((
                "Keep pinned permanently".into(),
                ItemMenu::TemporaryPin,
                Glyph::Pin,
            ));
        }
        if self.settings.show_separators {
            let present = self
                .settings
                .app_rule(&path)
                .is_some_and(|r| r.separator_before);
            e.push((
                (if present {
                    "Remove separator before app"
                } else {
                    "Add separator before app"
                })
                .into(),
                ItemMenu::ToggleSeparator,
                Glyph::Info,
            ));
        }
        if !wins.is_empty() && self.settings.context_window_actions {
            if !self.settings.restore_group_actions {
                e.push((
                    "Minimize application windows".into(),
                    ItemMenu::MinimizeApp,
                    Glyph::Window,
                ));
            }
            e.push((
                "Minimize other applications".into(),
                ItemMenu::MinimizeOthers,
                Glyph::Window,
            ));
        }
        for (label, action) in self.window_action_choices(&path, &wins) {
            e.push((label.into(), ItemMenu::WindowAction(action), Glyph::Window));
        }
        e.push(("-".into(), ItemMenu::None, Glyph::Separator));
        e.push((
            "Show in folder".into(),
            ItemMenu::ShowInFolder,
            Glyph::Folder,
        ));
        e.push(("Properties".into(), ItemMenu::Properties, Glyph::Info));
        if !wins.is_empty() {
            e.push(("-".into(), ItemMenu::None, Glyph::Separator));
            e.push((
                if wins.len() > 1 {
                    "Close all windows".into()
                } else {
                    "Close window".into()
                },
                ItemMenu::CloseAll,
                Glyph::Close,
            ));
        }
        self.previews.dismiss();
        platform::clickaway::set_active(false);
        let choice = menu::modern_popup(self.hwnd, &e, self.light, scale);
        platform::clickaway::set_active(self.quick_open);
        match choice {
            Some(ItemMenu::Activate(h)) => {
                if let Some(window) = wins.iter().find(|w| w.hwnd == h) {
                    shell::activate_window(window);
                }
            }
            Some(ItemMenu::RecentDestinations) => {
                self.open_app_recent(name, path, wins.first().cloned())
            }
            Some(ItemMenu::Launch) => {
                let _ = launcher::launch(&path, &args);
                self.launching.insert(key, Instant::now());
            }
            Some(ItemMenu::LaunchElevated) => {
                if let Err(e) = shell::launch_elevated(&path, &args) {
                    self.notify(e.to_string());
                    self.open_panel(true);
                }
            }
            Some(ItemMenu::TogglePin) => {
                if pinned {
                    self.unpin_key(&key);
                } else {
                    self.pin(name, path, args);
                }
            }
            Some(ItemMenu::TemporaryPin) => {
                if self.settings.lock_dock_layout {
                    self.notify("Dock layout is locked.".into());
                    return;
                }
                if pinned {
                    self.pin(name, path, args);
                } else if self.temporary_pins.len() < 64 {
                    self.temporary_pins.push(PinnedApp { name, path, args });
                    self.rebuild();
                }
            }
            Some(ItemMenu::ToggleSeparator) => {
                if self.settings.lock_dock_layout {
                    self.notify("Dock layout is locked.".into());
                    return;
                }
                if let Some(rule) = self
                    .settings
                    .app_rules
                    .iter_mut()
                    .find(|rule| key_of(&rule.app) == key)
                {
                    rule.separator_before = !rule.separator_before;
                } else if self.settings.app_rules.len() < 128 {
                    self.settings.app_rules.push(crate::settings::AppRule {
                        app: path,
                        separator_before: true,
                        ..Default::default()
                    });
                }
                self.queue_preference_save();
                self.rebuild();
            }
            Some(ItemMenu::WindowAction(action)) => {
                self.application_window_action(action, &path, &wins)
            }
            Some(ItemMenu::MinimizeApp) => {
                for window in &wins {
                    if !window.minimized {
                        shell::minimize_window(window);
                    }
                }
            }
            Some(ItemMenu::MinimizeOthers) => {
                for window in self
                    .snapshot
                    .windows
                    .iter()
                    .filter(|w| w.current_desktop && !w.minimized && key_of(&w.exe) != key)
                {
                    shell::minimize_window(window);
                }
                if let Some(window) = wins.first() {
                    shell::activate_window(window);
                }
            }
            Some(ItemMenu::MuteNotifications) => {
                if self.settings.muted_apps.contains(&key) {
                    self.settings.muted_apps.retain(|k| k != &key);
                } else {
                    self.settings.muted_apps.push(key);
                }
                self.queue_preference_save();
            }
            Some(ItemMenu::ShowInFolder) => shell::show_in_folder(&path),
            Some(ItemMenu::Properties) => shell::properties(&path),
            Some(ItemMenu::CloseAll) => {
                for w in &wins {
                    shell::close_window(w)
                }
            }
            _ => {}
        }
    }

    fn drag_pointer(&self, fallback: Pos2, ppp: f32) -> Pos2 {
        if self.last_place.2 > 0 {
            if let Some((x, y)) = appearance::cursor_position() {
                return pos2(
                    (x - self.last_place.0) as f32 / ppp,
                    (y - self.last_place.1) as f32 / ppp,
                );
            }
        }
        fallback
    }

    fn update_previews(
        &mut self,
        ctx: &Context,
        lay: &DockLayout,
        area: Option<windows::Win32::Foundation::RECT>,
        ppp: f32,
    ) {
        use windows::Win32::Foundation::RECT;
        let Some(bounds) = area else {
            self.previews.dismiss();
            return;
        };
        let disabled = self.app_no_previews
            || self.app_quiet
            || self.activity.user_idle
            || self.settings.performance_profile.constrained()
            || self.presentation
            || self.environment.remote
            || self.settings.low_resource_mode
            || self.gaming_active
            || !self.settings.live_previews
            || self.quick_open
            || self.secondary_panel.is_some()
            || self.dock_drag.is_some()
            || self.dragging.is_some()
            || ctx.input(|i| {
                (i.pointer.any_down() && !self.previews.is_open()) || i.key_pressed(Key::Escape)
            });
        if disabled {
            self.previews.dismiss();
            return;
        }
        // The dock's compact rendering surface is moved and resized by Win32.
        // Map egui's logical coordinates relative to the monitor, not the
        // movable viewport, into absolute physical screen coordinates.
        let to_screen = |r: Rect| RECT {
            left: bounds.left + ((r.left() - lay.screen.left()) * ppp).floor() as i32,
            top: bounds.top + ((r.top() - lay.screen.top()) * ppp).floor() as i32,
            right: bounds.left + ((r.right() - lay.screen.left()) * ppp).ceil() as i32,
            bottom: bounds.top + ((r.bottom() - lay.screen.top()) * ppp).ceil() as i32,
        };
        let targets: Vec<_> = self
            .items
            .iter()
            .zip(&lay.items)
            .filter(|(item, layout)| {
                item.alive
                    && (item.windows.len() > 1
                        || (item.windows.len() == 1 && self.settings.show_tooltips))
                    && layout.rect.is_positive()
            })
            .map(|(item, layout)| preview::Target {
                key: &item.key,
                name: &item.name,
                artwork: item
                    .custom_artwork_key
                    .as_ref()
                    .and_then(|key| self.preview_art.get(key))
                    .or_else(|| self.preview_art.get(&item.artwork_key)),
                windows: &item.windows,
                icon: to_screen(layout.rect),
                // Include the entire icon/dock height so a moved top-edge
                // dock and magnified icons cannot overlap the thumbnails.
                anchor: to_screen(if self.settings.dock_edge.vertical() {
                    Rect::from_min_max(
                        pos2(lay.panel.left().min(layout.rect.left()), layout.rect.top()),
                        pos2(
                            lay.panel.right().max(layout.rect.right()),
                            layout.rect.bottom(),
                        ),
                    )
                } else {
                    Rect::from_min_max(
                        pos2(layout.rect.left(), lay.panel.top().min(layout.rect.top())),
                        pos2(
                            layout.rect.right(),
                            lay.panel.bottom().max(layout.rect.bottom()),
                        ),
                    )
                }),
                edge: self.settings.dock_edge,
            })
            .collect();
        if self.previews.update(
            self.hwnd,
            &targets,
            bounds,
            ppp,
            preview::Style {
                light: self.light,
                blur: self.settings.effective_glass()
                    && self.settings.dock_glass_blur
                    && !self.safe_mode,
                animate: self.animation_enabled(),
            },
            self.settings.preview_delay_ms,
        ) {
            // Native DWM renders the thumbnails itself. Poll only to bridge
            // pointer travel to the separate popup, not to capture images.
            let pace = self.animation_interval();
            ctx.request_repaint_after(if self.previews.fading() {
                pace
            } else {
                Duration::from_millis(40).max(pace)
            });
        }
    }

    fn update_native_surface(
        &mut self,
        ctx: &Context,
        lay: &DockLayout,
        area: Option<windows::Win32::Foundation::RECT>,
        ppp: f32,
        viewport: Rect,
    ) {
        // Start the opening fade once the panel can be seen, not while its
        // window is still being resized. Cleared below when it is ready.
        if self.quick_waiting {
            self.quick = Spring::at(0.0);
        }
        let dragging = !(self.quick_open && self.page == Page::Launcher)
            && (self.dragging.is_some() || self.dock_drag.is_some());
        let popup = (self.page != Page::Launcher && (self.quick_open || self.quick.v > 0.01))
            .then(|| self.quick_rect(lay));
        // An open panel can be dragged anywhere on the monitor. Resizing the surface
        // when that starts would make the panel blink, so it is wide from the start.
        let full = dragging || popup.is_some();
        let mut origin = viewport.min;
        let mut w = (viewport.width() * ppp).round().max(1.) as i32;
        let mut h = (viewport.height() * ppp).round().max(1.) as i32;
        if let Some(a) = area {
            let vertical = self.settings.dock_edge.vertical();
            let (x, y) = self.edge_position();
            let axis_screen = if vertical {
                crate::geometry::transpose_rect(lay.screen)
            } else {
                lay.screen
            };
            let (x, y) = if vertical { (y, x) } else { (x, y) };
            let axis_popup = popup.map(|p| {
                if vertical {
                    crate::geometry::transpose_rect(p)
                } else {
                    p
                }
            });
            let mut target = crate::geometry::compact_canvas(
                axis_screen,
                self.envelope_width(),
                x,
                y,
                axis_popup,
                full,
            );
            if matches!(self.settings.dock_edge, DockEdge::Top | DockEdge::Left) {
                let envelope =
                    crate::geometry::dock_rect(axis_screen, vec2(self.envelope_width(), 99.), x, y);
                target = target
                    .union(envelope.expand2(vec2(12., 145.)))
                    .intersect(axis_screen);
            }
            if vertical {
                target = crate::geometry::transpose_rect(target);
            }
            // On the release frame the layout was drawn at the previous
            // position. Keep it visible until the next frame has caught up.
            target = target.union(lay.panel.expand(if self.settings.dock_shadow > 0 {
                6.0
            } else {
                2.0
            }));
            if let Some(tip) = self.tooltip_rect {
                target = target.union(tip.expand(2.));
            }
            target = target.intersect(lay.screen);
            if popup.is_some() {
                // Windows treats a window of exactly the monitor's size as full screen.
                if self.settings.dock_edge == DockEdge::Right {
                    target.min.x += 1.0 / ppp;
                } else {
                    target.max.x -= 1.0 / ppp;
                }
            }
            let l = ((target.left() - lay.screen.left()) * ppp).floor() as i32;
            let t = ((target.top() - lay.screen.top()) * ppp).floor() as i32;
            let r = ((target.right() - lay.screen.left()) * ppp).ceil() as i32;
            let b = ((target.bottom() - lay.screen.top()) * ppp).ceil() as i32;
            let next = (a.left + l, a.top + t, (r - l).max(1), (b - t).max(1));
            if self.last_place != next {
                self.dock_acrylic.restack();
                self.quick_acrylic.restack();
                // Never expose an unpainted full-monitor drawable during resize.
                if !appearance::set_hit_regions(self.hwnd, &[]) {
                    ctx.request_repaint_after(Duration::from_millis(16));
                    return;
                }
                self.last_hit.clear();
            }
            if self.last_place != next
                && appearance::place(self.hwnd, next.0, next.1, next.2, next.3)
            {
                self.last_place = next;
                self.last_hit.clear();
                ctx.request_repaint();
                return;
            }
            if self.last_place != next {
                ctx.request_repaint_after(Duration::from_millis(16));
                return;
            }
            if self.last_place.2 > 0 {
                origin = lay.screen.min
                    + vec2(
                        (self.last_place.0 - a.left) as f32 / ppp,
                        (self.last_place.1 - a.top) as f32 / ppp,
                    );
                w = self.last_place.2;
                h = self.last_place.3;
            }
        }
        // Wait for egui to observe the resized drawable before exposing it.
        if self.last_hit.is_empty()
            && self.last_place.2 > 0
            && (((viewport.width() * ppp).round() as i32 - w).abs() > 2
                || ((viewport.height() * ppp).round() as i32 - h).abs() > 2)
        {
            ctx.request_repaint_after(Duration::from_millis(16));
            return;
        }
        if self.concealed() {
            self.quick_acrylic.hide();
            self.dock_acrylic.hide();
            self.window_motion.hide();
            if (!self.native_hidden || !self.last_hit.is_empty())
                && appearance::set_hit_regions(self.hwnd, &[])
            {
                self.native_hidden = true;
                self.last_hit.clear();
            }
            return;
        }
        if self.native_hidden {
            self.native_hidden = false;
            self.last_hit.clear();
        }
        use crate::geometry::HitRegion;
        let px = |r: Rect| HitRegion::rect(crate::geometry::pixel_rect(r, origin, ppp, w, h));
        let mut hit = Vec::with_capacity(8);
        if dragging {
            hit.push(HitRegion::rect((0, 0, w, h)));
        } else {
            let radius =
                crate::geometry::dock_corner_radius(lay.panel, self.settings.effective_roundness());
            let shadow = if self.settings.dock_shadow > 0 {
                4.0
            } else {
                0.0
            };
            hit.push(crate::geometry::dock_hit_region(
                lay.panel.expand(shadow),
                radius + shadow,
                origin,
                ppp,
                w,
                h,
            ));
            // Icons that fit inside the glass don't need any extra GDI rectangles.
            // Only the visible overhang of magnified/bouncing icons is added.
            hit.extend(lay.icon_overhangs().map(px));
            if let Some(tooltip) = self.tooltip_rect {
                if tooltip.is_positive() {
                    hit.push(px(tooltip));
                }
            }
            if let Some(q) = popup {
                if q.is_positive() {
                    if self.page != Page::Launcher {
                        hit.push(crate::geometry::dock_hit_region(
                            q,
                            if self.page == Page::Quick {
                                controls::QUICK_RADIUS
                            } else {
                                controls::PANEL_RADIUS
                            },
                            origin,
                            ppp,
                            w,
                            h,
                        ));
                    } else {
                        hit.push(px(q));
                    }
                }
            }
        }
        hit.retain(HitRegion::is_positive);
        let region_ready = if hit == self.last_hit {
            true
        } else if appearance::set_hit_regions(self.hwnd, &hit) {
            // The regions were cleared because the window was moved or resized.
            if self.last_hit.is_empty() {
                appearance::sync_pointer(self.hwnd);
            }
            self.last_hit = hit;
            true
        } else {
            self.last_hit.clear();
            ctx.request_repaint_after(Duration::from_millis(100));
            false
        };
        if region_ready && self.quick_waiting {
            self.quick_waiting = false;
            ctx.request_repaint();
        }
        self.quick_acrylic
            .set_blur_sigma(Some(controls::QUICK_BLUR_SIGMA));
        let was_active = self.quick_acrylic.active();
        self.quick_acrylic
            .set_opacity(self.quick.v * controls::QUICK_BLUR);
        if region_ready
            && (self.quick_open || self.quick_acrylic.can_fade())
            && self.page != Page::Launcher
            && !dragging
            && !self.safe_mode
            && !self.settings.low_resource_mode
            && self.settings.control_center_blur
            && self.native_switches.pending.is_none()
            && self.last_place.2 > 0
        {
            if let Some(q) = popup.filter(|q| q.is_positive()) {
                // Convert the exact popup rectangle from logical viewport coordinates
                // into the currently installed native surface. No full-screen blur.
                let (l, t, r, b) = crate::geometry::pixel_rect(q, origin, ppp, w, h);
                let radius = if self.page == Page::Quick {
                    controls::QUICK_RADIUS
                } else {
                    controls::PANEL_RADIUS
                };
                let diameter = (2. * radius * ppp).round() as i32;
                if area.is_some()
                    && r > l
                    && b > t
                    && ((r - l) as f32 - q.width() * ppp).abs() < 3.
                    && ((b - t) as f32 - q.height() * ppp).abs() < 3.
                {
                    self.quick_acrylic.set_tint(controls::QUICK_TINT);
                    self.quick_acrylic.show(
                        self.hwnd,
                        self.last_place.0 + l,
                        self.last_place.1 + t,
                        r - l,
                        b - t,
                        diameter,
                        self.light,
                    );
                } else {
                    self.quick_acrylic.hide();
                }
            } else {
                self.quick_acrylic.hide();
            }
        } else {
            self.quick_acrylic.hide();
        }
        if was_active != self.quick_acrylic.active() {
            ctx.request_repaint();
        }
        let was_glass = self.dock_acrylic.active();
        // The dock keeps its glass while a panel is open: its backdrop is stacked
        // right below the panel's, so neither competes for the same position.
        if self.settings.effective_glass()
            && self.settings.dock_glass_blur
            && region_ready
            && !(self.quick_open && self.page == Page::Launcher)
            && !self.settings.low_resource_mode
            && !self.gaming_active
            && !self.safe_mode
            && !dragging
            && self.resize_drag.is_none()
            && area.is_some()
        {
            let (l, t, r, b) = crate::geometry::pixel_rect(lay.panel, origin, ppp, w, h);
            let full = crate::geometry::pixel_rect_unclipped(lay.panel, origin, ppp);
            let (left, top, ..) = self.last_place;
            let radius =
                crate::geometry::dock_corner_radius(lay.panel, self.settings.effective_roundness());
            if r > l && b > t && self.last_place.2 > 0 {
                self.dock_acrylic.set_tint(controls::QUICK_TINT);
                self.dock_acrylic.set_opacity(controls::QUICK_BLUR);
                self.dock_acrylic
                    .set_blur_sigma(Some(controls::QUICK_BLUR_SIGMA));
                self.dock_acrylic.show_clipped(
                    self.quick_acrylic.stack_under(self.hwnd),
                    (left + l, top + t, r - l, b - t),
                    // While sliding, part of the dock is past the screen edge.
                    (
                        left + full.0,
                        top + full.1,
                        full.2 - full.0,
                        full.3 - full.1,
                    ),
                    (radius * ppp * 2.0).round() as i32,
                    self.light,
                );
            } else {
                self.dock_acrylic.hide();
            }
        } else {
            self.dock_acrylic.hide();
        }
        if was_glass != self.dock_acrylic.active() {
            ctx.request_repaint();
        }
    }

    fn workspace_popup(&self, hwnd: HWND) {
        let choices: Vec<(String, &'static [u16])> = vec![
            ("Window overview".into(), &[0x5b, 0x09]),
            ("Show desktop".into(), &[0x5b, 0x44]),
            ("Previous virtual desktop".into(), &[0x5b, 0x11, 0x25]),
            ("Next virtual desktop".into(), &[0x5b, 0x11, 0x27]),
        ];
        if let Some(keys) = menu::popup(hwnd, &choices) {
            let _ = shell::shortcut(keys);
        }
    }

    fn dock_menu(&mut self, ctx: &Context) {
        let mut e: Vec<(String, DockMenu)> = vec![];
        e.push(("DesktopUI settings…".into(), DockMenu::Settings));
        if !self.settings.lock_dock_layout && self.settings.undo_unpin && self.last_unpin.is_some()
        {
            e.push(("Undo last unpin".into(), DockMenu::UndoUnpin));
        }
        e.push(("Windows taskbar settings…".into(), DockMenu::WindowsTaskbar));
        e.push(("Search Windows".into(), DockMenu::Shortcut(&[0x5b, 0x53])));
        e.push(("Task view".into(), DockMenu::Shortcut(&[0x5b, 0x09])));
        if self.settings.workspace_menu {
            e.push((
                "Previous virtual desktop".into(),
                DockMenu::Shortcut(&[0x5b, 0x11, 0x25]),
            ));
            e.push((
                "Next virtual desktop".into(),
                DockMenu::Shortcut(&[0x5b, 0x11, 0x27]),
            ));
        }
        if self.settings.desktop_reveal_action {
            e.push(("Show desktop".into(), DockMenu::Shortcut(&[0x5b, 0x44])));
        }
        e.push(("Notifications".into(), DockMenu::Shortcut(&[0x5b, 0x4e])));
        e.push((
            "Native Quick Settings".into(),
            DockMenu::Shortcut(&[0x5b, 0x41]),
        ));
        e.push(("-".into(), DockMenu::None));
        e.push((
            if self.settings.mode == Mode::Floating {
                "Replace Windows taskbar (auto-hide it)".into()
            } else {
                "Back to floating dock (restore taskbar)".into()
            },
            DockMenu::ToggleMode,
        ));
        e.push((
            if platform::autostart::is_enabled() {
                "✓ Start with Windows".into()
            } else {
                "Start with Windows".into()
            },
            DockMenu::ToggleAutostart,
        ));
        if !self.settings.lock_dock_layout && self.monitors.len() > 1 {
            for n in 0..self.monitors.len() {
                if n != self.settings.monitor {
                    e.push((
                        format!("Move dock to display {}", n + 1),
                        DockMenu::MoveTo(n),
                    ));
                }
            }
        }
        e.push(("-".into(), DockMenu::None));
        let update_label = match &self.update {
            UpdateStatus::Available(r) => format!("Update {} available…", r.version),
            _ => "Check for updates…".into(),
        };
        e.push((update_label, DockMenu::Update));
        e.push(("-".into(), DockMenu::None));
        e.push(("Quit DesktopUI".into(), DockMenu::Quit));
        match menu::popup(self.hwnd, &e) {
            Some(DockMenu::Settings) => self.open_panel(true),
            Some(DockMenu::UndoUnpin) => self.undo_last_unpin(),
            Some(DockMenu::Shortcut(keys)) => {
                self.close_panel();
                let _ = shell::shortcut(keys);
            }
            Some(DockMenu::WindowsTaskbar) => {
                self.close_panel();
                shell::open_uri("ms-settings:taskbar");
            }
            Some(DockMenu::ToggleMode) => {
                let mode = if self.settings.mode == Mode::Floating {
                    Mode::Replacement
                } else {
                    Mode::Floating
                };
                if self.set_mode(mode) {
                    self.save_preferences();
                } else {
                    self.open_panel(true);
                }
            }
            Some(DockMenu::ToggleAutostart) => {
                self.control(Control::Startup(!platform::autostart::is_enabled()), ctx)
            }
            Some(DockMenu::MoveTo(n)) if !self.settings.lock_dock_layout => {
                self.release_work_area();
                self.select_monitor(n);
                self.sync_work_area();
                self.save_preferences();
                ctx.request_repaint();
            }
            Some(DockMenu::Update) => self.open_updates(ctx),
            Some(DockMenu::Quit) => ctx.send_viewport_cmd(ViewportCommand::Close),
            _ => {}
        }
    }
}

impl eframe::App for DockApp {
    fn clear_color(&self, _: &Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.finish_restore();
        self.quick_acrylic.hide();
        self.dock_acrylic.hide();
        self.window_motion.hide();
        self.previews.dismiss();
        self.secondary_docks.clear();
        self.secondary_panel = None;
        self.identify_until = None;
        platform::win_key::set_enabled(false);
        platform::topbar_appbar::unregister();
        platform::appbar::unregister();
        if let Err(error) = platform::taskbar::restore_with_retry(2) {
            tracing::warn!("Taskbar restore pending on exit; recovery journal retained: {error}");
        }
        self.flush_preferences(true);
    }

    fn update(&mut self, ctx: &Context, _f: &mut eframe::Frame) {
        crate::platform::process_metrics::frame();
        if crate::startup_health::panicked() {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        let now = Instant::now();
        if self
            .restoring
            .as_ref()
            .is_some_and(|w| self.window_motion.arrived(w.hwnd))
        {
            self.finish_restore();
        }
        controls::preload_launcher_wallpaper(ctx);
        if let Some((announce, result)) = self.writer.take_result() {
            match result {
                Ok(())
                    if announce
                        && !self
                            .notice
                            .as_ref()
                            .is_some_and(|(m, _)| m.starts_with("Failed")) =>
                {
                    self.notify("Success · Settings saved".into())
                }
                Ok(()) => {}
                Err(error) => self.notify(format!("Failed · Settings not saved: {error}")),
            }
        }
        self.finish_pin_import();
        if let Some(result) = self.pin_repair_rx.as_ref().map(|rx| rx.try_recv()) {
            match result {
                Ok(repairs) => {
                    self.pin_repair_rx = None;
                    if repairs.is_empty() {
                        self.notify("No unambiguous broken pins found. Refresh the app catalogue if needed.".into());
                    } else if !self.safe_mode && self.desktop_preview.is_none() {
                        let review = repairs
                            .iter()
                            .map(|(old, new)| {
                                format!(
                                    "{}: {} → {}",
                                    old.name,
                                    old.path.display(),
                                    new.path.display()
                                )
                            })
                            .collect::<Vec<_>>()
                            .join("\n");
                        if shell::confirm_user_action(
                            self.hwnd,
                            "Repair pinned shortcuts",
                            &format!("Replace these missing paths?\n\n{review}"),
                        ) {
                            for (old, new) in repairs {
                                if let Some(pin) =
                                    self.settings.pinned.iter_mut().find(|p| **p == old)
                                {
                                    *pin = new;
                                }
                            }
                            self.rebuild();
                            self.inspect_pins();
                            self.queue_preference_save();
                        }
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.pin_repair_rx = None;
                    self.notify("Pinned shortcut check could not finish.".into());
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if platform::health_monitor::take_recovery() {
            self.control(Control::Restore, ctx);
            self.notify("Responsiveness recovery · Windows desktop integrations released.".into());
        }
        if self.environment_at.elapsed() >= Duration::from_secs(3) {
            self.environment = platform::process_metrics::environment();
            self.environment_at = now;
        }
        if let Some((_, until)) = self.desktop_preview.as_ref() {
            if now >= *until || !self.settings_open {
                self.revert_desktop_preview(ctx);
            } else {
                ctx.request_repaint_after(Duration::from_millis(250));
            }
        }
        if let Some(until) = self.launcher_deadline {
            if now >= until && self.launcher_loading {
                self.launcher_loading = false;
                self.notify("App catalogue is taking too long. Cached apps remain available; waiting for the existing worker.".into());
            }
        }
        self.repaint_budget_ns.store(
            self.animation_interval().as_nanos() as u64,
            Ordering::Relaxed,
        );
        let wall = SystemTime::now();
        // A long frame gap may be system resume, a clock change, or an OS stall.
        // Refresh read-only state without treating it as permission to re-hide Explorer.
        let native_resume = platform::notifications::take_resume();
        let resumed = native_resume
            || now.saturating_duration_since(self.last_frame) > Duration::from_secs(15)
            || wall
                .duration_since(self.last_wall_frame)
                .is_ok_and(|gap| gap > Duration::from_secs(15));
        self.last_wall_frame = wall;
        let previous_cursor = self.cursor_cache;
        self.cursor_cache = appearance::cursor_position();
        if self.settings.suspend_inactive_displays {
            if previous_cursor != self.cursor_cache {
                let display = self.cursor_cache.and_then(|(x, y)| {
                    self.monitors
                        .iter()
                        .find(|m| {
                            x >= m.full.left
                                && x < m.full.right
                                && y >= m.full.top
                                && y < m.full.bottom
                        })
                        .map(|m| m.handle.0 as isize)
                });
                self.activity.activate(display, now);
            }
            if self.activity_foreground != self.snapshot.foreground {
                self.activity_foreground = self.snapshot.foreground;
                let display = self
                    .snapshot
                    .windows
                    .iter()
                    .find(|w| w.hwnd == self.snapshot.foreground)
                    .map(|w| w.monitor_handle);
                self.activity.activate(display, now);
            }
            if self.activity.due(now) {
                let idle = platform::activity::input_idle();
                let displays: Vec<_> = self.monitors.iter().map(|m| m.handle.0 as isize).collect();
                let foreground = self
                    .snapshot
                    .windows
                    .iter()
                    .find(|w| w.hwnd == self.snapshot.foreground)
                    .map(|w| w.monitor_handle);
                let pointer = self.cursor_cache.and_then(|(x, y)| {
                    self.monitors
                        .iter()
                        .find(|m| {
                            x >= m.full.left
                                && x < m.full.right
                                && y >= m.full.top
                                && y < m.full.bottom
                        })
                        .map(|m| m.handle.0 as isize)
                });
                self.activity
                    .sample(now, idle, &displays, foreground.or(pointer));
                if self.activity.user_idle {
                    self.trim_icon_cache();
                }
            }
            // Focus/interaction in any DesktopUI panel always wakes navigation.
            if self.quick_open
                || self.settings_open && self.settings_visible
                || self.secondary_panel.is_some()
            {
                self.activity.user_idle = false;
            }
        }
        let rule = self
            .snapshot
            .windows
            .iter()
            .find(|w| w.hwnd == self.snapshot.foreground)
            .and_then(|w| self.settings.app_rule(&w.exe));
        self.app_quiet = rule.is_some_and(|r| r.quiet_dock);
        self.app_no_previews = rule.is_some_and(|r| r.no_previews);
        let need_foreground = (self.settings.top_bar_enabled
            && (self.settings.top_bar_desktop_only || !self.settings.top_bar_fullscreen))
            || self.settings.intelligent_hide
            || self.settings.fullscreen_hide
            || self.settings.gaming_optimization
            || self.settings.quiet_fullscreen
            || (self.settings.dynamic_transparency
                && (self.settings.effective_glass()
                    || (self.settings.dock_display_count > 1
                        && self
                            .settings
                            .extra_displays
                            .iter()
                            .any(|d| d.glass == Some(true)))))
            || self.settings.focus_profile == 2;
        if need_foreground
            && (resumed
                || self.foreground_at.elapsed()
                    >= Duration::from_millis(if self.settings.low_resource_mode {
                        250
                    } else if self.quick_open
                        || self.secondary_panel.is_some()
                        || self.settings.intelligent_hide
                        || self.settings.fullscreen_hide
                    {
                        100
                    } else {
                        200
                    }))
        {
            self.foreground_at = now;
            self.foreground_cache = appearance::foreground_bounds(self.hwnd);
            if let Some((place, _)) = self.foreground_cache {
                self.last_front = Some((appearance::foreground_handle(), place));
            }
        } else if !need_foreground {
            self.foreground_cache = None;
        }
        if self.settings.system_accent_glass
            && (resumed || self.glass_color_at.elapsed() >= Duration::from_secs(2))
        {
            self.glass_color_at = now;
            self.glass_color = appearance::system_glass_color();
        }
        // Do not re-query native DWM bounds on every animation frame.
        // Reassess quickly on resume and when leaving fullscreen.
        let was_gaming = self.gaming_active;
        if !self.settings.gaming_optimization
            && !self.settings.quiet_fullscreen
            && self.settings.focus_profile != 2
        {
            self.fullscreen_active = false;
        } else if resumed || self.gaming_checked.elapsed() >= Duration::from_millis(250) {
            self.gaming_checked = now;
            self.fullscreen_active = self.foreground_cache.is_some_and(|(r, zoomed)| {
                !zoomed
                    && self.monitors.iter().any(|m| {
                        (r.left - m.full.left).abs() <= 3
                            && (r.top - m.full.top).abs() <= 3
                            && (r.right - m.full.right).abs() <= 3
                            && (r.bottom - m.full.bottom).abs() <= 3
                    })
            });
        }
        self.gaming_active = self.settings.focus_profile == 3
            || (self.settings.gaming_optimization && self.fullscreen_active);
        if was_gaming != self.gaming_active {
            self.previews.dismiss();
            if !self.gaming_active {
                platform::winwatch::refresh();
                self.request_missing_dock_icons();
                self.refresh_controls();
                ctx.request_repaint();
            }
        }
        if self.settings.gaming_optimization || self.settings.quiet_fullscreen {
            ctx.request_repaint_after(Duration::from_millis(if self.activity.user_idle {
                1000
            } else {
                250
            }));
        }
        platform::set_resource_mode(
            self.settings.low_resource_mode
                || self.settings.performance_profile.constrained()
                || self.activity.user_idle
                || self.gaming_active
                || self.environment.remote
                || self.environment.memory_constrained
                || self.presentation
                || (self.settings.battery_saver_mode && self.power.battery_saver),
            self.quick_open
                || self.secondary_panel.is_some()
                || (self.settings_open && self.settings_visible),
        );
        if resumed {
            self.activity.reset(now);
            self.previews.dismiss();
            self.secondary_docks.clear();
            self.secondary_panel = None;
            self.quick_acrylic.hide();
            self.hover = Spring::at(0.0);
            self.launching.clear();
            self.minimizing.clear();
            self.background_overlap = false;
            // Re-negotiate DesktopUI's work area; do not overwrite the native
            // taskbar preference journal merely because Windows resumed.
            self.release_work_area();
            self.refresh_monitor_selection();
            self.foreground_at = now.checked_sub(Duration::from_secs(1)).unwrap_or(now);
            self.refresh_controls();
            platform::power::refresh();
            platform::winwatch::refresh();
            self.request_missing_dock_icons();
            self.native_widgets = platform::widgets::enabled();
            self.last_hit.clear();
            if native_resume {
                controls::record_diagnostic("Recovery: Windows resume broadcast");
            } else {
                controls::record_diagnostic("Recovery: long frame gap fallback");
            }
        }
        let dt = ((now - self.last_frame).as_secs_f32()
            * self.settings.animation_speed
            * self.settings.animation_profile.speed())
        .clamp(0.001, 0.05);
        self.last_frame = now;
        if let Some(result) = self
            .startup_change
            .as_ref()
            .and_then(|rx| match rx.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("Startup worker stopped unexpectedly".into()))
                }
                Err(mpsc::TryRecvError::Empty) => None,
            })
        {
            self.startup_change = None;
            self.startup = platform::autostart::is_enabled();
            match result {
                Ok(()) => self.notify("Success · Startup preference updated".into()),
                Err(e) => self.notify(format!("Failed · Startup registration: {e}")),
            }
        }
        if self.startup_change.is_some() && ctx.input(|i| i.viewport().close_requested()) {
            // Do not interrupt a live Task Scheduler transaction on normal exit.
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.notify(
                "Startup preference is being saved. Try closing again when it finishes.".into(),
            );
        }
        if (self.quick_open && self.page == Page::Launcher)
            || self
                .secondary_panel
                .as_ref()
                .is_some_and(|p| p.is_launcher())
        {
            if self.file_search.busy && self.file_search_at.elapsed() > Duration::from_secs(12) {
                let query = self.file_search.query.clone();
                self.cancel_file_search();
                self.file_search.query = query;
                self.file_search.limited = true;
                self.notify(
                    "File search timed out. Try again or use Windows File Explorer.".into(),
                );
            } else {
                self.flush_file_search(ctx);
            }
        } else {
            if self.pending_file_search.is_some()
                || self.file_search.busy
                || !self.file_search.query.is_empty()
            {
                self.cancel_file_search();
            }
            ctx.memory_mut(|memory| memory.surrender_focus(Id::new("launcher-search")));
        }
        self.receive_media(ctx);
        self.drain(ctx);
        self.finish_media_open(ctx);
        self.drain_notifications(ctx);
        if self.icon_retry_at.elapsed() >= Duration::from_secs(5) {
            self.icon_retry_at = now;
            self.request_missing_dock_icons();
            // Avoid evicting textures in the middle of launcher scrolling.
            if !self.quick_open {
                self.trim_icon_cache();
            }
        }
        // Bounded, session-local metadata history; never record message bodies.
        if self.badge_calculated_at.elapsed() >= Duration::from_millis(125) || resumed {
            self.badge_calculated_at = now;
            let badges = self.notification_badges();
            for (key, badge) in &badges {
                if self.settings.notification_history
                    && self.last_badges.get(key).is_none_or(|(n, attention)| {
                        badge.count > *n || (badge.attention && !attention)
                    })
                {
                    if let Some(item) = self.notification_model.iter().find(|it| &it.key == key) {
                        self.badge_history.insert(
                            0,
                            (
                                key.clone(),
                                item.name.clone(),
                                if badge.count > 0 {
                                    format!("{} new", badge.count)
                                } else {
                                    "Attention requested".into()
                                },
                                now,
                            ),
                        );
                    }
                }
            }
            if !self.settings.notification_history {
                self.badge_history.clear();
            }
            self.badge_history.truncate(50);
            self.last_badges = badges
                .iter()
                .map(|(k, b)| (k.clone(), (b.count, b.attention)))
                .collect();
            self.frame_badges = badges;
        }
        let mut refresh_bin = false;
        while let Ok(update) = self.extras_rx.try_recv() {
            use platform::dock_extras::Update::*;
            match update {
                Folder(request, path, result)
                    if request == self.destination_request
                        && self.folder.as_ref() == Some(&path)
                        && self.destination_title.is_none() =>
                {
                    match result {
                        Ok(entries) => {
                            self.folder_animation_at = Instant::now();
                            self.folder_entries = entries;
                            self.folder_error = None;
                            if self.settings.stack_icons && !self.settings.low_resource_mode {
                                let paths: Vec<_> = self.folder_entries.iter().take(24)
                                .filter(|e| matches!(e.path.components().next(), Some(std::path::Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_)))
                                    && !e.path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("lnk") || ext.eq_ignore_ascii_case("url")))
                                .map(|e|e.path.clone()).collect();
                                for path in paths {
                                    self.request_icon(path);
                                }
                            }
                        }
                        Err(e) => {
                            self.folder_error = Some(e);
                        }
                    }
                }
                Copied(folder, result) => match result {
                    Ok(()) => {
                        self.notify("File copied. The original was kept.".into());
                        if self.folder.as_ref() == Some(&folder)
                            && self.page == Page::FolderStack
                            && self.destination_title.is_none()
                        {
                            self.open_stack(folder);
                        }
                    }
                    Err(error) => self.notify(error),
                },
                Folders(paths) => {
                    self.stack_paths = paths.iter().map(|p| key_of(p)).collect();
                    self.rebuild();
                }
                AppRecent(request, result)
                    if request == self.destination_request && self.destination_title.is_some() =>
                {
                    self.folder_animation_at = Instant::now();
                    match result {
                        Ok(entries) => {
                            self.folder_entries = entries;
                            self.folder_error = if self.folder_entries.is_empty() {
                                Some("No supported recent documents are available.".into())
                            } else {
                                None
                            };
                        }
                        Err(error) => self.folder_error = Some(error),
                    }
                }
                Recent(entries) => self.recent_documents = entries,
                Recycle(count) => {
                    // Windows shows different artwork for an empty and a full bin.
                    if self.recycle_count.map(|n| n > 0) != count.map(|n| n > 0) {
                        for it in self.items.iter().filter(|i| i.kind == ItemKind::Recycle) {
                            self.icon_validated.remove(&it.artwork_key);
                            self.requested.remove(&it.artwork_key);
                        }
                        refresh_bin = true;
                    }
                    self.recycle_count = count;
                }
                _ => {}
            }
        }
        if refresh_bin {
            self.request_missing_dock_icons();
        }
        while let Ok(reply) = self.native_switch_rx.try_recv() {
            self.native_switches.pending = None;
            if let Some((which, on)) = reply.other {
                self.native_switches.set(which, Some(on));
            }
            match reply.result {
                Ok(on) => {
                    self.native_switches.set(reply.which, Some(on));
                    self.notify(format!(
                        "Success · {} {}",
                        reply.which.label(),
                        if on { "on" } else { "off" }
                    ));
                }
                Err(message) => {
                    self.native_switches.set(reply.which, None);
                    if reply.which == platform::native_quick::Switch::Airplane {
                        // Do not open any Windows UI automatically. The tile's
                        // separate settings arrow is the explicit fallback.
                        self.notify(format!("{message} · Use the Airplane mode settings arrow."));
                    } else {
                        self.notify(message);
                        if shell::confirm_user_action(self.hwnd, "Windows quick setting unavailable",
                            &format!("DesktopUI could not verify the {} switch. Open the Windows Settings page to change it manually?", reply.which.label())) {
                            self.close_panel();
                            shell::open_uri("ms-settings:nightlight");
                        }
                    }
                }
            }
            self.refresh_controls();
        }
        if platform::maintenance::requested() {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        self.handle_update_timer(ctx);
        let shell = platform::taskbar::shell_handle();
        let shell_broadcast = platform::notifications::take_shell_changed();
        if shell_broadcast || shell != self.shell_handle {
            self.release_work_area();
            self.shell_handle = shell;
            if shell.is_some() {
                self.refresh_monitor_selection();
                self.native_widgets = platform::widgets::enabled();
                self.launcher_refreshed = None;
                if self.quick_open && self.page == Page::Launcher {
                    self.refresh_launcher();
                }
                self.refresh_controls();
                platform::winwatch::refresh();
                self.request_missing_dock_icons();
                controls::record_diagnostic("Recovery: Explorer taskbar handle changed");
            }
            if self.settings.mode == Mode::Replacement {
                self.shell_recovery |= !self.replacement_pending;
                self.replacement_pending = true;
                self.replacement_attempt_at = now;
                self.sync_replacement_controls();
            }
        }
        if shell.is_none() {
            ctx.request_repaint_after(Duration::from_millis(75));
        }
        if platform::notifications::take_display_changed()
            || self.monitors_at.elapsed()
                > Duration::from_secs(if self.gaming_active { 10 } else { 3 })
        {
            self.refresh_monitor_selection();
            self.native_widgets = platform::widgets::enabled();
            self.monitors_at = now;
            if self.settings.mode == Mode::Replacement
                && !self.replacement_pending
                && platform::taskbar::is_auto_hidden() == Some(false)
            {
                platform::appbar::unregister();
                self.appbar_height = -1;
                match platform::taskbar::relinquish() {
                    Ok(()) => {
                        self.settings.mode = Mode::Floating;
                        self.shell_recovery = false;
                        self.replacement_pending = false;
                        self.sync_replacement_controls();
                        self.save_preferences();
                        self.notify("Windows taskbar restored · floating mode".into());
                    }
                    Err(e) => self.notify(e.to_string()),
                }
            }
            if self.startup_restore_pending && !platform::taskbar::recovery_pending() {
                self.startup_restore_pending = false;
                self.sync_replacement_controls();
            }
            if self.settings.mode == Mode::Floating
                && shell.is_some()
                && platform::taskbar::recovery_pending()
            {
                // Recover journals on the next available Explorer instance,
                // even when the user has already selected Floating.
                match platform::taskbar::recover() {
                    Ok(()) => {
                        self.startup_restore_pending = false;
                        self.sync_replacement_controls();
                    }
                    Err(e) => {
                        self.startup_restore_pending = true;
                        tracing::warn!("Waiting for taskbar restoration: {e}");
                    }
                }
            }
            if self.settings.mode == Mode::Replacement
                && !self.replacement_pending
                && platform::taskbar::is_auto_hidden() == Some(true)
            {
                // Native auto-hide also needs a watchdog when explicit edge
                // suppression is OFF.
                let armed = platform::taskbar::ensure_watcher().and_then(|_| {
                    if self.settings.edge_suppression_enabled() {
                        platform::taskbar::set_edge_suppression(true)
                    } else {
                        Ok(())
                    }
                });
                if let Err(e) = armed {
                    self.set_mode(Mode::Floating);
                    self.save_preferences();
                    self.notify(format!("Failed · Taskbar watchdog: {e}. Switched to Floating; restoration will retry."));
                }
            }
            self.startup = platform::autostart::is_enabled();
        }
        self.retry_replacement(ctx);
        if self
            .notice
            .as_ref()
            .is_some_and(|(_, t)| t.elapsed() >= Duration::from_secs(5))
        {
            self.notice = None;
        }
        if self
            .save_at
            .is_some_and(|t| t.elapsed() > Duration::from_millis(400))
        {
            self.save_at = None;
            let announce = std::mem::take(&mut self.save_notice);
            if !self.safe_mode && self.desktop_preview.is_none() {
                self.writer.queue(self.settings.clone(), announce);
                ctx.request_repaint_after(Duration::from_millis(500));
            }
        }
        if self.quick_open
            && matches!(self.page, Page::Quick | Page::Display)
            && self.brightness_at.elapsed() > Duration::from_secs(12)
        {
            let _ = self
                .brightness_tx
                .try_send(BrightnessCmd::Refresh(self.settings.monitor));
            self.brightness_at = now;
        }
        if self.quick_open && self.detail_refresh_at.elapsed() > Duration::from_secs(12) {
            self.detail_refresh_at = now;
            if self.page == Page::Wifi
                && self.radios.wifi != Some(false)
                && !self.wifi_list.busy
                && self.wifi_list.message.is_none()
            {
                self.wifi_list.busy = true;
                if self.wifi_tx.try_send(wifi::Cmd::Refresh).is_err() {
                    self.wifi_list.busy = false;
                }
            }
            if self.page == Page::Bluetooth
                && self.radios.bluetooth != Some(false)
                && !self.bluetooth_list.busy
                && self.bluetooth_list.message.is_none()
            {
                self.bluetooth_list.busy = true;
                if self.bluetooth_tx.try_send(bluetooth::Cmd::Refresh).is_err() {
                    self.bluetooth_list.busy = false;
                }
            }
        }
        if self.quick_open && ctx.input(|i| i.key_pressed(Key::Escape)) {
            if self.page == Page::Launcher && self.panel_input.power_menu_open {
                self.panel_input.power_menu_open = false;
                self.panel_input.autofocus = true;
                ctx.request_repaint();
            } else if self.page != Page::Launcher {
                self.close_panel();
            }
        }
        let ppp = ctx.pixels_per_point();
        if self.resize_drag.is_none()
            && platform::icons::set_rest_px((self.settings.icon_size * ppp).round() as u32)
        {
            // Resample for the new size so resting icons stay pixel exact.
            self.start_logo = self.start_art.as_ref().map(|art| start_texture(ctx, art));
            self.icon_validated.clear();
            self.requested.clear();
            self.request_missing_dock_icons();
        }
        let viewport = ctx.screen_rect();
        let ptr = ctx.input(|i| i.pointer.hover_pos());
        // Native display broadcasts and full topology refresh handle immediate
        // changes. A cheap periodic probe catches missed work-area events.
        if self.monitor_probe_at.elapsed() >= Duration::from_millis(250) {
            self.monitor_probe_at = Instant::now();
            if let Some(cached) = self.monitors.get(self.settings.monitor).copied() {
                match platform::monitors::Mon::geometry_from_handle(cached.handle) {
                    None => self.release_work_area(),
                    Some(live)
                        if live.work != cached.work
                            || live.full != cached.full
                            || live.dpi != cached.dpi =>
                    {
                        self.refresh_monitor_selection()
                    }
                    _ => {}
                }
            }
        }
        self.sync_work_area();
        let mon = self.monitors.get(self.settings.monitor).copied();
        let drawn_monitor = self.settings.monitor;
        let drawn_edge = self.settings.dock_edge;
        let area = mon.map(|m| {
            if let Some(strip) = platform::appbar::reserved_rect() {
                // Keep the other OS work-area edges, but include our own
                // strip in the drawing canvas (the shell excludes it for apps).
                let mut area = m.work;
                match self.settings.dock_edge {
                    DockEdge::Top => {
                        area.top = strip.top;
                        area.left = strip.left;
                        area.right = strip.right;
                    }
                    DockEdge::Bottom => {
                        area.bottom = strip.bottom;
                        area.left = strip.left;
                        area.right = strip.right;
                    }
                    DockEdge::Left => {
                        area.left = strip.left;
                        area.top = strip.top;
                        area.bottom = strip.bottom;
                    }
                    DockEdge::Right => {
                        area.right = strip.right;
                        area.top = strip.top;
                        area.bottom = strip.bottom;
                    }
                }
                if area.left < area.right && area.top < area.bottom {
                    area
                } else {
                    m.full
                }
            } else if self.dock_drag.is_some()
                || (self.settings.mode == Mode::Replacement && !self.replacement_pending)
            {
                m.full
            } else {
                m.work
            }
        });
        // All layout math uses monitor coordinates translated into the CURRENT
        // native window. The compact surface can move without moving logical anchors.
        let screen = if let Some(a) = area {
            let size = vec2(
                (a.right - a.left) as f32 / ppp,
                (a.bottom - a.top) as f32 / ppp,
            );
            self.max_width = ((if self.settings.dock_edge.vertical() {
                size.y
            } else {
                size.x
            }) - 24.)
                .max(220.);
            let offset = if self.last_place.2 > 0 {
                vec2(
                    (a.left - self.last_place.0) as f32 / ppp,
                    (a.top - self.last_place.1) as f32 / ppp,
                )
            } else {
                Vec2::ZERO
            };
            Rect::from_min_size(Pos2::ZERO + offset, size)
        } else {
            viewport
        };
        if self.quick_open && self.page == Page::Launcher {
            self.draw_launcher_window(ctx, dt);
            controls::record_first_frame();
            crate::startup_health::frame_completed();
            platform::health_monitor::completed();
            return;
        }
        let hover_panel = self.dock_panel(screen);
        // True foreground bounds are in physical desktop pixels, unlike egui's
        // compact viewport coordinates. Re-evaluate after every monitor/edge move.
        let cursor = area.and_then(|a| {
            self.cursor_cache.map(|(x, y)| {
                screen.min + vec2((x - a.left) as f32 / ppp, (y - a.top) as f32 / ppp)
            })
        });
        let foreground = self.foreground_cache;
        self.glass_overlap = false;
        let (overlap, fullscreen) = if let (Some(a), Some(m), Some((r, zoomed))) =
            (area, mon, foreground)
        {
            let bounds = Rect::from_min_max(
                screen.min + vec2((r.left - a.left) as f32 / ppp, (r.top - a.top) as f32 / ppp),
                screen.min
                    + vec2(
                        (r.right - a.left) as f32 / ppp,
                        (r.bottom - a.top) as f32 / ppp,
                    ),
            );
            let full = !zoomed
                && (r.left - m.full.left).abs() <= 3
                && (r.top - m.full.top).abs() <= 3
                && (r.right - m.full.right).abs() <= 3
                && (r.bottom - m.full.bottom).abs() <= 3;
            let foreground_overlap = bounds.intersect(hover_panel).is_positive();
            self.glass_overlap = foreground_overlap;
            if self.settings.foreground_only_hide {
                self.background_overlap = false;
            }
            if self.settings.intelligent_hide
                && !self.settings.foreground_only_hide
                && !foreground_overlap
                && now.saturating_duration_since(self.last_overlap_scan)
                    >= Duration::from_millis(if self.settings.low_resource_mode {
                        500
                    } else {
                        250
                    })
            {
                self.last_overlap_scan = now;
                self.background_overlap = self
                    .snapshot
                    .windows
                    .iter()
                    .filter(|w| !w.minimized && w.current_desktop)
                    .take(20)
                    .any(|w| {
                        appearance::window_bounds(HWND(w.hwnd as *mut c_void), self.hwnd)
                            .is_some_and(|(r, _)| {
                                let rect = Rect::from_min_max(
                                    screen.min
                                        + vec2(
                                            (r.left - a.left) as f32 / ppp,
                                            (r.top - a.top) as f32 / ppp,
                                        ),
                                    screen.min
                                        + vec2(
                                            (r.right - a.left) as f32 / ppp,
                                            (r.bottom - a.top) as f32 / ppp,
                                        ),
                                );
                                rect.intersect(hover_panel).is_positive()
                            })
                    });
            }
            (
                self.settings.intelligent_hide && (foreground_overlap || self.background_overlap),
                (self.settings.fullscreen_hide || self.settings.focus_profile == 2) && full,
            )
        } else {
            self.background_overlap = false;
            (false, false)
        };
        let cursor_other_dock = self.settings.cursor_display_only
            && self.settings.dock_display_count > 1
            && self.cursor_cache.is_some_and(|(x, y)| {
                secondary_docks::selected_monitors(
                    &self.monitors,
                    self.settings.monitor,
                    self.settings.dock_display_count,
                )
                .iter()
                .any(|m| {
                    x >= m.full.left && x < m.full.right && y >= m.full.top && y < m.full.bottom
                })
            });
        let was_hidden = self.visibility.hidden;
        let changed = self.visibility.update(
            crate::dock_features::VisibilityInput {
                overlap,
                fullscreen: fullscreen || cursor_other_dock,
                at_edge: cursor.is_some_and(|p| {
                    crate::dock_features::reveal_edge(
                        screen,
                        hover_panel,
                        self.settings.dock_edge,
                        p,
                        self.settings.reveal_sensitivity,
                    )
                }),
                inside: cursor.is_some_and(|p| hover_panel.expand(8.).contains(p)),
                hold_open: self.quick_open
                    || self.dock_drag.is_some()
                    || self.dragging.is_some()
                    || self.resize_drag.is_some()
                    || self.previews.is_open(),
                reveal_delay: Duration::from_millis(self.settings.reveal_delay_ms as u64),
                hide_delay: Duration::from_millis(self.settings.hide_delay_ms as u64),
            },
            now,
        );
        if changed || was_hidden != self.visibility.hidden {
            self.tooltip_rect = None;
            ctx.request_repaint();
        }
        if self.settings.intelligent_hide
            || self.settings.fullscreen_hide
            || self.settings.cursor_display_only
            || self.settings.focus_profile == 2
        {
            ctx.request_repaint_after(Duration::from_millis(
                if self.visibility.hidden
                    && cursor.is_some_and(|p| {
                        crate::dock_features::reveal_edge(
                            screen,
                            hover_panel,
                            self.settings.dock_edge,
                            p,
                            self.settings.reveal_sensitivity,
                        ) || hover_panel.expand(8.).contains(p)
                    })
                {
                    60
                } else if self.settings.low_resource_mode {
                    180
                } else {
                    140
                },
            ));
        }
        let zone = hover_panel.expand(self.head().max(30.0));
        let in_zone = !self.visibility.hidden
            && !self.quick_open
            && self.dock_drag.is_none()
            && (self.previews.is_open()
                || self.dragging.is_some()
                || ptr.map_or(false, |p| zone.contains(p)));
        if in_zone && !self.previews.is_open() && ctx.input(|i| i.raw_scroll_delta.y.abs() > 0.0) {
            let step = ctx.input(|i| i.raw_scroll_delta.y);
            let scroll_target = if self.settings.scroll_switch_windows {
                let current = self.layout(
                    screen,
                    self.hover.v,
                    self.mag_x
                        + if self.settings.dock_edge.vertical() {
                            screen.top()
                        } else {
                            screen.left()
                        },
                );
                ptr.and_then(|p| {
                    self.items
                        .iter()
                        .zip(&current.items)
                        .find(|(item, l)| {
                            item.alive && !item.windows.is_empty() && l.rect.contains(p)
                        })
                        .map(|(item, _)| item)
                })
            } else {
                None
            };
            if let Some(item) = scroll_target {
                Self::cycle_windows(&item.windows, self.snapshot.foreground, step < 0.0);
            } else if step < 0.0 {
                self.item_offset = self
                    .item_offset
                    .saturating_add(1)
                    .min(self.items.len().saturating_sub(self.capacity()));
            } else {
                self.item_offset = self.item_offset.saturating_sub(1);
            }
        }
        let moving = self.animate_dock(ctx, screen, ptr, in_zone, dt);
        let mut moving = moving;

        let axis = if self.settings.dock_edge.vertical() {
            screen.top()
        } else {
            screen.left()
        };
        let mut lay = self.layout(screen, self.hover.v, self.mag_x + axis);
        let sliding = self.settings.animate_reveal
            && self.settings.animations
            && !self.gaming_active
            && !self.settings.low_resource_mode
            && !self.motion_reduced()
            && !(self.settings.battery_saver_mode && self.power.battery_saver)
            && !self.quick_open
            && self.dragging.is_none()
            && self.dock_drag.is_none();
        let slide_to = if self.visibility.hidden { 1.0 } else { 0.0 };
        if sliding {
            moving |= self.slide.step(slide_to, dt, 190.0, 1.0);
        } else {
            self.slide = Spring::at(slide_to);
        }
        if self.slide.v > 0.0 && !self.concealed() {
            // Travel past the nearest screen edge. The native window is clipped
            // to this monitor, so the dock never appears on a neighbouring one.
            let edge = self.settings.dock_edge;
            let distance = match edge {
                DockEdge::Bottom => screen.bottom() - lay.panel.top(),
                DockEdge::Top => lay.panel.bottom() - screen.top(),
                DockEdge::Left => lay.panel.right() - screen.left(),
                DockEdge::Right => screen.right() - lay.panel.left(),
            };
            let d = distance.max(0.0) * self.slide.v.clamp(0.0, 1.0);
            let offset = match edge {
                DockEdge::Bottom => vec2(0.0, d),
                DockEdge::Top => vec2(0.0, -d),
                DockEdge::Left => vec2(-d, 0.0),
                DockEdge::Right => vec2(d, 0.0),
            };
            for rect in [
                &mut lay.panel,
                &mut lay.status,
                &mut lay.start,
                &mut lay.settings_app,
                &mut lay.widgets,
                &mut lay.media,
            ] {
                if rect.is_positive() {
                    *rect = rect.translate(offset);
                }
            }
            for item in &mut lay.items {
                if item.rect.is_positive() {
                    item.rect = item.rect.translate(offset);
                }
            }
        }
        self.last_panel = lay.panel.translate(-screen.min.to_vec2());
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        let drop_target = if !dropped.is_empty() && !self.visibility.hidden {
            cursor.or(ptr).and_then(|p| {
                self.items
                    .iter()
                    .zip(&lay.items)
                    .find(|(it, l)| it.alive && l.rect.is_positive() && l.rect.contains(p))
                    .map(|(it, _)| (it.path.clone(), it.args.clone(), it.kind))
            })
        } else {
            None
        };
        let drop_on_panel =
            !self.visibility.hidden && cursor.or(ptr).is_some_and(|p| lay.panel.contains(p));

        if !self.visibility.hidden
            && (self.settings.spring_loaded_folders || self.settings.file_drop_focus)
            && ctx.input(|i| !i.raw.hovered_files.is_empty())
        {
            let target = cursor.and_then(|p| {
                self.items
                    .iter()
                    .zip(&lay.items)
                    .find(|(it, l)| {
                        l.rect.contains(p)
                            && ((self.settings.spring_loaded_folders
                                && it.kind == ItemKind::Folder)
                                || (self.settings.file_drop_focus
                                    && matches!(it.kind, ItemKind::App | ItemKind::Recent)
                                    && !it.windows.is_empty()
                                    && self
                                        .settings
                                        .app_rule(&it.path)
                                        .is_some_and(|r| r.accept_files)))
                    })
                    .map(|(it, _)| (it.key.clone(), it.path.clone()))
            });
            if let Some((key, path)) = target {
                if self.spring_hover.as_ref().is_none_or(|(k, _, _)| k != &key) {
                    self.spring_hover = Some((key, now, false));
                }
                if let Some((_, at, opened)) = &mut self.spring_hover {
                    if !*opened && at.elapsed() > Duration::from_millis(650) {
                        *opened = true;
                        if let Some(item) = self.items.iter().find(|it| it.alive && it.path == path)
                        {
                            if item.kind == ItemKind::Folder {
                                let _ = launcher::launch(&path, "");
                            } else if let Some(window) = item.windows.first() {
                                shell::activate_window(window);
                            }
                        }
                    }
                }
            } else {
                self.spring_hover = None;
            }
        } else {
            self.spring_hover = None;
        }
        // Quick Settings: dismiss on outside click (inside our window here; other windows via the mouse hook)
        platform::clickaway::set_active(self.quick_open && self.page != Page::Launcher);
        if self.quick_open && self.page != Page::Launcher && ctx.input(|i| i.pointer.any_pressed())
        {
            if let Some(p) = ptr {
                if !self.quick_rect(&lay).contains(p)
                    && !lay.status.contains(p)
                    && !lay.start.contains(p)
                    && !lay.settings_app.contains(p)
                    && !lay.media.contains(p)
                {
                    self.close_panel();
                }
            }
        }
        if self.dragging.is_some() || ctx.input(|i| i.pointer.primary_down()) {
            self.last_centers = self
                .items
                .iter()
                .zip(&lay.items)
                .filter(|(_, l)| l.rect.is_positive())
                .map(|(it, l)| {
                    (
                        it.key.clone(),
                        if self.settings.dock_edge.vertical() {
                            l.rect.center().y
                        } else {
                            l.rect.center().x
                        },
                    )
                })
                .collect();
        }
        let mut actions: Vec<Action> = vec![];
        CentralPanel::default()
            .frame(Frame::none())
            .show(ctx, |ui| {
                if !self.concealed() {
                    self.draw(ui, &lay, &mut actions);
                }
            });
        self.follow_minimized(&lay, ctx.pixels_per_point());
        for a in actions {
            self.handle(a, ctx, &lay);
        }

        // Release the temporary full-screen hit region even when a drag loses capture.
        if !ctx.input(|i| i.pointer.primary_down()) {
            if self.dock_drag.is_some() {
                self.move_dock_from_cursor(ptr.unwrap_or(lay.panel.center()), &lay, ppp, true);
                ctx.request_repaint();
            }
            if self.dragging.take().is_some() {
                ctx.request_repaint();
            }
        }

        if self.quick_open && self.page == Page::Launcher {
            ctx.request_repaint();
        } else if drawn_monitor == self.settings.monitor && drawn_edge == self.settings.dock_edge {
            self.update_native_surface(ctx, &lay, area, ppp, viewport);
            if !self.visibility.hidden {
                self.update_previews(ctx, &lay, area, ppp);
            } else {
                self.previews.dismiss();
            }
        } else {
            // Never place a frame calculated on the old monitor back onto it.
            self.quick_acrylic.hide();
            self.last_hit.clear();
            ctx.request_repaint();
        }
        for file in dropped.into_iter().filter_map(|f| f.path) {
            if let Some((path, args, kind)) = &drop_target {
                self.open_dropped_file(path, args, *kind, file);
            } else if drop_on_panel {
                self.pin_dropped(file);
            }
        }
        self.draw_secondary_docks(ctx);
        self.draw_settings_window(ctx);
        self.draw_display_identification(ctx);
        self.draw_welcome(ctx);
        self.draw_whats_new(ctx);
        controls::record_first_frame();
        crate::startup_health::frame_completed();
        platform::health_monitor::completed();
        if let Some((_, created)) = self.notice.as_ref() {
            ctx.request_repaint_after(Duration::from_secs(5).saturating_sub(created.elapsed()));
        }
        if let Some(at) = self.save_at {
            ctx.request_repaint_after(Duration::from_millis(401).saturating_sub(at.elapsed()));
        }
        if !self.concealed()
            && (moving
                || (!self.settings.adaptive_rendering
                    && !self.settings.low_resource_mode
                    && !self.gaming_active))
        {
            // In adaptive mode idle frames are driven by events and the idle timer.
            ctx.request_repaint_after(self.animation_interval());
        } else {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
    }
}

// ---------- hand-drawn status glyphs (no icon fonts needed) ----------
fn arc(c: Pos2, r: f32, a0: f32, a1: f32) -> Vec<Pos2> {
    (0..=10)
        .map(|i| {
            let a = a0 + (a1 - a0) * i as f32 / 10.0;
            c + vec2(a.cos(), a.sin()) * r
        })
        .collect()
}

fn format_clock(hour: u16, minute: u16, use_24h: bool) -> String {
    if use_24h {
        format!("{hour:02}:{minute:02}")
    } else {
        let h = if hour % 12 == 0 { 12 } else { hour % 12 };
        let period = if hour < 12 { "AM" } else { "PM" };
        format!("{h}:{minute:02} {period}")
    }
}

fn draw_wifi(
    p: &Painter,
    c: Pos2,
    signal: u32,
    connected: bool,
    radio: Option<bool>,
    internet: bool,
    fg: Color32,
) {
    // A blocked SSID/location query does NOT prove Wi-Fi is off. Draw the
    // full symbol in all states and only dim signal segments when known.
    let lit = if connected {
        ((signal.clamp(1, 100) + 32) / 33).min(3)
    } else {
        0
    };
    let (a0, a1) = (-std::f32::consts::PI * 0.82, -std::f32::consts::PI * 0.18);
    for (i, r) in [5.0f32, 9.0, 13.0].iter().enumerate() {
        let opacity = if (i as u32) < lit {
            1.0
        } else if !connected && radio != Some(false) {
            0.82 // Unknown signal: keep the full glyph visibly neutral.
        } else {
            0.52
        };
        p.add(PathShape::line(
            arc(c, *r, a0, a1),
            Stroke::new(1.8_f32, fg.gamma_multiply(opacity)),
        ));
    }
    p.circle_filled(
        c,
        1.7,
        fg.gamma_multiply(if connected || internet { 1.0 } else { 0.70 }),
    );
    if radio == Some(false) && !connected {
        p.line_segment(
            [c + vec2(-9.0, -13.0), c + vec2(8.5, 3.0)],
            Stroke::new(1.7_f32, fg),
        );
    }
}

#[cfg(test)]
mod dock_layout_tests {
    use super::*;

    #[test]
    fn every_magnified_icon_may_leave_the_panel() {
        let panel = Rect::from_min_size(pos2(100.0, 10.0), vec2(600.0, 60.0));
        let icon = |x: f32, size: f32| {
            Rect::from_min_size(pos2(panel.left() + x, panel.top() + 9.0), Vec2::splat(size))
        };
        let mut lay = DockLayout {
            screen: Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)),
            panel,
            items: vec![ItemLayout {
                rect: icon(240.0, 48.0),
            }],
            status: Rect::NOTHING,
            divider_x: 0.0,
            start: icon(10.0, 48.0),
            settings_app: icon(160.0, 48.0),
            widgets: Rect::NOTHING,
            media: Rect::NOTHING,
        };
        assert_eq!(lay.icon_overhangs().count(), 0, "resting icons fit");

        lay.start = icon(10.0, 65.0);
        lay.widgets = icon(80.0, 65.0);
        lay.settings_app = icon(160.0, 65.0);
        lay.items[0].rect = icon(240.0, 65.0);
        let shown: Vec<Rect> = lay.icon_overhangs().collect();
        for rect in [lay.start, lay.widgets, lay.settings_app, lay.items[0].rect] {
            assert!(shown.iter().any(|r| r.contains_rect(rect)), "{rect:?}");
        }
    }
}

#[cfg(test)]
mod clock_tests {
    use super::format_clock;
    #[test]
    fn clock_handles_noon_midnight_and_leading_zero() {
        assert_eq!(format_clock(0, 5, false), "12:05 AM");
        assert_eq!(format_clock(12, 0, false), "12:00 PM");
        assert_eq!(format_clock(23, 45, false), "11:45 PM");
        assert_eq!(format_clock(0, 5, true), "00:05");
        assert_eq!(format_clock(23, 45, true), "23:45");
    }
}

fn draw_volume(p: &Painter, c: Pos2, level: f32, muted: bool, fg: Color32) {
    let s = Stroke::new(1.6_f32, fg);
    p.add(Shape::convex_polygon(
        vec![
            c + vec2(-9.0, -3.0),
            c + vec2(-5.0, -3.0),
            c + vec2(0.0, -8.0),
            c + vec2(0.0, 8.0),
            c + vec2(-5.0, 3.0),
            c + vec2(-9.0, 3.0),
        ],
        fg,
        Stroke::NONE,
    ));
    if muted {
        p.line_segment([c + vec2(3.0, -4.0), c + vec2(10.0, 4.0)], s);
        p.line_segment([c + vec2(10.0, -4.0), c + vec2(3.0, 4.0)], s);
    } else {
        let waves = if level > 0.66 {
            3
        } else if level > 0.33 {
            2
        } else if level > 0.0 {
            1
        } else {
            0
        };
        for i in 0..waves {
            p.add(PathShape::line(
                arc(c + vec2(1.0, 0.0), 4.0 + i as f32 * 3.4, -0.9, 0.9),
                s,
            ));
        }
    }
}

fn draw_battery(
    p: &Painter,
    c: Pos2,
    pct: Option<u8>,
    charging: bool,
    ac_online: bool,
    fg: Color32,
) {
    let body = Rect::from_center_size(c, vec2(22.0, 11.0));
    p.rect_stroke(body, Rounding::same(2.5), Stroke::new(1.3_f32, fg));
    p.rect_filled(
        Rect::from_center_size(pos2(body.right() + 2.0, c.y), vec2(2.2, 4.5)),
        Rounding::same(1.0),
        fg,
    );
    if let Some(v) = pct {
        let f = (v as f32 / 100.0).clamp(0.0, 1.0);
        let col = if v <= 20 && !ac_online {
            Color32::from_rgb(235, 80, 70)
        } else if charging || (v == 100 && ac_online) {
            Color32::from_rgb(70, 200, 110)
        } else {
            fg
        };
        p.rect_filled(
            Rect::from_min_size(
                body.min + vec2(2.0, 2.0),
                vec2((body.width() - 4.0) * f, body.height() - 4.0),
            ),
            Rounding::same(1.2),
            col,
        );
    }
    if charging {
        p.add(PathShape::line(
            vec![
                c + vec2(1.5, -4.5),
                c + vec2(-2.5, 0.5),
                c + vec2(0.5, 0.5),
                c + vec2(-1.5, 4.5),
            ],
            Stroke::new(
                1.5_f32,
                if fg.r() > 128 {
                    Color32::BLACK
                } else {
                    Color32::WHITE
                },
            ),
        ));
    }
}

#[cfg(test)]
mod system_confirmation_tests {
    use super::*;

    #[test]
    fn new_desktop_integration_needs_consent_but_restoration_does_not() {
        let old = Settings {
            top_bar_enabled: false,
            avoid_window_overlap: false,
            ..Settings::default()
        };
        let mut next = old.clone();
        next.icon_size += 1.0;
        assert!(!desktop_change_needs_confirmation(&old, &next));
        next.top_bar_enabled = true;
        assert!(desktop_change_needs_confirmation(&old, &next));
        assert!(!desktop_change_needs_confirmation(&next, &old));
        next = old.clone();
        next.avoid_window_overlap = true;
        assert!(desktop_change_needs_confirmation(&old, &next));
        assert!(!desktop_change_needs_confirmation(&next, &old));
    }

    #[test]
    fn session_decline_is_not_consent_and_grant_does_not_reprompt() {
        let start = Instant::now();
        let mut consent = SessionConsent::default();
        assert!(consent.can_prompt(start));
        consent.record(false, start);
        assert!(!consent.allowed && !consent.can_prompt(start));
        assert!(consent.can_prompt(start + Duration::from_secs(2)));
        consent.record(true, start + Duration::from_secs(2));
        assert!(consent.allowed);
        assert!(!consent.can_prompt(start + Duration::from_secs(5)));
        assert!(!SessionConsent::default().allowed);
    }
}
