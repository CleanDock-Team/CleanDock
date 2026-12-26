//! Window chrome the way real docks do it: tool-window + no-activate + topmost, DWM blur-behind on the panel
//! region only, and a window region so transparent areas don't eat desktop clicks.
use crate::geometry::HitRegion;
use windows::{
    core::PWSTR,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::Threading::{
            OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
            PROCESS_QUERY_LIMITED_INFORMATION,
        },
        UI::{
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
};

/// Stop Windows painting a classic title bar over the borderless root window
/// when another surface (for example Win+Shift+S) takes focus. The window region
/// turns off DWM frame rendering, so the default handler would draw it with GDI.
unsafe extern "system" fn frame_guard(
    h: HWND,
    m: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    // Undocumented themed-caption paint messages (WM_NCUAHDRAW*).
    const NCUAHDRAWCAPTION: u32 = 0x00AE;
    const NCUAHDRAWFRAME: u32 = 0x00AF;
    match m {
        WM_NCPAINT | NCUAHDRAWCAPTION | NCUAHDRAWFRAME => LRESULT(0),
        // Still forward, so winit tracks focus; -1 means "do not repaint".
        WM_NCACTIVATE => DefSubclassProc(h, m, w, LPARAM(-1)),
        WM_NCDESTROY => {
            let _ = RemoveWindowSubclass(h, Some(frame_guard), id);
            DefSubclassProc(h, m, w, l)
        }
        _ => DefSubclassProc(h, m, w, l),
    }
}

pub fn style_window(hwnd: HWND) {
    unsafe {
        let _ = SetWindowSubclass(hwnd, Some(frame_guard), 0x4446, 0);
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(
            hwnd,
            GWL_EXSTYLE,
            ex | WS_EX_TOOLWINDOW.0 as isize | WS_EX_NOACTIVATE.0 as isize,
        );
    }
}

/// Use a black color key for the TopBar only. Its artwork is non-black.
/// Keep the existing no-activate style and roll back on failure.
pub fn enable_topbar_alpha(hwnd: HWND) -> bool {
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_LAYERED.0 as isize);
        if SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_COLORKEY).is_ok() {
            true
        } else {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex);
            false
        }
    }
}

/// Verify that the compositor still has the key after a viewport update.
pub fn topbar_color_key_active(hwnd: HWND) -> bool {
    unsafe {
        if GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_LAYERED.0 as isize == 0 {
            return false;
        }
        let mut key = COLORREF(0);
        let mut flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
        GetLayeredWindowAttributes(hwnd, Some(&mut key), None, Some(&mut flags)).is_ok()
            && key == COLORREF(0)
            && flags.contains(LWA_COLORKEY)
    }
}

pub fn show_topbar_without_activation(hwnd: HWND) {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
    }
}

/// Position a TopBar popup before revealing its first complete frame.
pub fn prepare_topbar_popup(hwnd: HWND, desired: RECT, ready: bool) -> bool {
    place_if_changed(hwnd, desired);
    let mut actual = RECT::default();
    // The HWND is a borrowed current-process viewport validated by the caller.
    let placed = unsafe { GetWindowRect(hwnd, &mut actual) }.is_ok() && actual == desired;
    if ready && placed {
        ensure_topmost(hwnd);
        show_topbar_without_activation(hwnd);
        true
    } else {
        hide_topbar_popup(hwnd);
        false
    }
}

/// Let the alpha painted by an extra viewport reach the desktop.
///
/// eframe drops the transparency of every window after the first when the OpenGL
/// driver reports no "transparent" pixel format, even though DWM can still blend
/// them. Such a window is solid black behind its translucent fill, which also
/// hides the glass below it. The empty region asks DWM for alpha without a blur.
pub fn enable_transparency(hwnd: HWND) -> bool {
    use windows::Win32::Graphics::Dwm::{
        DwmEnableBlurBehindWindow, DWM_BB_BLURREGION, DWM_BB_ENABLE, DWM_BLURBEHIND,
    };
    // SAFETY: `hwnd` is a live window of this process, and the region is owned
    // here and freed after the call, which copies it.
    unsafe {
        let region = CreateRectRgn(0, 0, -1, -1);
        let result = DwmEnableBlurBehindWindow(
            hwnd,
            &DWM_BLURBEHIND {
                dwFlags: DWM_BB_ENABLE | DWM_BB_BLURREGION,
                fEnable: BOOL::from(true),
                hRgnBlur: region,
                fTransitionOnMaximized: BOOL::from(false),
            },
        );
        let _ = DeleteObject(HGDIOBJ(region.0));
        if let Err(e) = &result {
            tracing::warn!("Could not make a window transparent: {e}");
        }
        result.is_ok()
    }
}

/// Hide a known DesktopUI popup immediately while eframe retires its viewport.
pub fn hide_topbar_popup(hwnd: HWND) {
    // The caller resolved the current-process HWND by its exact popup title.
    unsafe {
        if IsWindowVisible(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
}

pub fn refresh_topbar(hwnd: HWND) {
    unsafe {
        let _ = InvalidateRect(hwnd, None, false);
    }
}

pub fn place(hwnd: HWND, x: i32, y: i32, w: i32, h: i32) -> bool {
    unsafe { SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE).is_ok() }
}

/// Tell the renderer where a resting pointer is after its window moved. It only
/// learns positions from mouse messages, so a click without moving the mouse
/// would otherwise land on the old spot.
pub fn sync_pointer(hwnd: HWND) {
    let Some((x, y)) = cursor_position() else {
        return;
    };
    let mut p = POINT { x, y };
    // SAFETY: plain queries about this process's live window; the posted
    // message carries only coordinates packed the way WM_MOUSEMOVE expects.
    unsafe {
        if WindowFromPoint(p) != hwnd
            || !windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut p).as_bool()
        {
            return;
        }
        let packed = ((p.y as u16 as u32) << 16) | p.x as u16 as u32;
        let _ = PostMessageW(hwnd, WM_MOUSEMOVE, WPARAM(0), LPARAM(packed as isize));
    }
}

pub fn cursor_position() -> Option<(i32, i32)> {
    let mut pt = POINT::default();
    unsafe { GetCursorPos(&mut pt) }.ok().map(|_| (pt.x, pt.y))
}

pub fn ensure_topmost(hwnd: HWND) {
    if unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } & WS_EX_TOPMOST.0 as isize == 0 {
        keep_topmost(hwnd);
    }
}

pub fn lower_launcher(hwnd: HWND) {
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            HWND_NOTOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

pub fn keep_topmost(hwnd: HWND) {
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}
pub fn set_interactive(hwnd: HWND, active: bool) {
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let style = if active {
            ex & !(WS_EX_NOACTIVATE.0 as isize)
        } else {
            ex | WS_EX_NOACTIVATE.0 as isize
        };
        if style != ex {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style);
        }
        if active {
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

pub fn set_hit_regions(hwnd: HWND, rects: &[HitRegion]) -> bool {
    apply_hit_regions(hwnd, rects, true)
}

pub fn set_topbar_hit_regions(hwnd: HWND, rects: &[HitRegion]) -> bool {
    apply_hit_regions(hwnd, rects, false)
}

fn apply_hit_regions(hwnd: HWND, rects: &[HitRegion], redraw: bool) -> bool {
    unsafe {
        let out = CreateRectRgn(0, 0, 0, 0);
        if out.0.is_null() {
            return false;
        }
        for region in rects {
            let (l, t, r, b) = region.bounds;
            if !region.is_positive() {
                continue;
            }
            let diameter = region.diameter.clamp(0, (r - l).min(b - t));
            let part = if diameter > 0 {
                CreateRoundRectRgn(l, t, r, b, diameter, diameter)
            } else {
                CreateRectRgn(l, t, r, b)
            };
            if part.0.is_null() {
                let _ = DeleteObject(HGDIOBJ(out.0));
                return false;
            }
            let ok = CombineRgn(out, out, part, RGN_OR).0 != 0;
            let _ = DeleteObject(HGDIOBJ(part.0));
            if !ok {
                let _ = DeleteObject(HGDIOBJ(out.0));
                return false;
            }
        }
        if SetWindowRgn(hwnd, out, redraw) == 0 {
            let _ = DeleteObject(HGDIOBJ(out.0));
            false
        } else {
            true
        }
    }
}

/// Shell surfaces are not real return-to-app targets. In particular, restoring
/// the native Start host on the second Win tap can bring Windows Start back
/// even though the keyboard hook consumed both taps.
unsafe fn native_start_surface(hwnd: HWND) -> bool {
    let root = GetAncestor(hwnd, GA_ROOT);
    let root = if root.0.is_null() { hwnd } else { root };
    let mut class = [0u16; 128];
    let n = GetClassNameW(root, &mut class);
    if n > 0
        && matches!(
            String::from_utf16_lossy(&class[..n as usize]).as_str(),
            "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "Start"
        )
    {
        return true;
    }

    let mut pid = 0;
    GetWindowThreadProcessId(root, Some(&mut pid));
    if pid == 0 {
        return false;
    }
    let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
        return false;
    };
    let mut path = vec![0u16; 32768];
    let mut len = path.len() as u32;
    let result = QueryFullProcessImageNameW(
        process,
        PROCESS_NAME_WIN32,
        PWSTR(path.as_mut_ptr()),
        &mut len,
    );
    let _ = CloseHandle(process);
    if result.is_err() || len == 0 || len as usize > path.len() {
        return false;
    }
    let path = String::from_utf16_lossy(&path[..len as usize]);
    let executable = path.rsplit(['\\', '/']).next().unwrap_or_default();
    matches!(
        executable.to_ascii_lowercase().as_str(),
        "startmenuexperiencehost.exe" | "searchhost.exe" | "searchapp.exe"
    )
}

/// Remember the app which had focus before a global launcher tap, without
/// saving native Start or taskbar windows as a return target.
pub fn foreground_window() -> Option<isize> {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() || unsafe { native_start_surface(hwnd) } {
        None
    } else {
        Some(hwnd.0 as isize)
    }
}

/// Only restore focus if the dock still owns it; never steal focus from
/// an app the user has subsequently clicked or reopen a native Start surface.
pub fn restore_foreground(dock: HWND, previous: isize) {
    unsafe {
        let target = HWND(previous as *mut std::ffi::c_void);
        if target != dock
            && GetForegroundWindow() == dock
            && IsWindow(target).as_bool()
            && !native_start_surface(target)
        {
            let _ = SetForegroundWindow(target);
        }
    }
}

/// True only for the Explorer desktop itself or the explicitly authorized
/// DesktopUI TopBar flyout. Do not treat arbitrary Explorer windows (including
/// File Explorer) or other DesktopUI windows as the desktop.
pub fn desktop_or_topbar_panel_foreground(panel_title: Option<&str>) -> bool {
    // All HWNDs are borrowed from the OS, never dereferenced or retained here.
    // No focus, shell, or taskbar state is changed by this read-only check.
    unsafe {
        let foreground = GetForegroundWindow();
        // Show Desktop and minimizing the last window can temporarily leave
        // no foreground window. Do not require a click on Explorer.
        if foreground.0.is_null() || IsIconic(foreground).as_bool() {
            return true;
        }
        if panel_title.and_then(owned_viewport) == Some(foreground) {
            return true;
        }
        // Clicking a status button can temporarily activate its own viewport.
        // Treat that viewport as desktop UI, not as an external application.
        let mut pid = 0;
        GetWindowThreadProcessId(foreground, Some(&mut pid));
        if pid == std::process::id() {
            let mut title = [0u16; 256];
            let len = GetWindowTextW(foreground, &mut title).max(0) as usize;
            if String::from_utf16_lossy(&title[..len]).starts_with("DesktopUI TopBar ") {
                return true;
            }
        }
        let shell = GetShellWindow();
        if shell.0.is_null() {
            return false;
        }
        if foreground == shell {
            return true;
        }
        // Explorer can use WorkerW to host another desktop surface. Require
        // the Shell desktop's process as well as its desktop window class.
        let root = GetAncestor(foreground, GA_ROOT);
        let foreground = if root.0.is_null() { foreground } else { root };
        if foreground == shell {
            return true;
        }
        let mut class = [0u16; 128];
        let len = GetClassNameW(foreground, &mut class);
        if len <= 0
            || !matches!(
                String::from_utf16_lossy(&class[..len as usize]).as_str(),
                "Progman" | "WorkerW"
            )
        {
            return false;
        }
        let mut shell_pid = 0;
        let mut foreground_pid = 0;
        GetWindowThreadProcessId(shell, Some(&mut shell_pid));
        GetWindowThreadProcessId(foreground, Some(&mut foreground_pid));
        shell_pid != 0 && shell_pid == foreground_pid
    }
}

/// Read only the foreground application's visible bounds. Never resize or
/// relocate another process's windows, and ignore the desktop and shell bars.
pub fn foreground_bounds(own: HWND) -> Option<(RECT, bool)> {
    window_bounds(unsafe { GetForegroundWindow() }, own)
}

/// The foreground window as an opaque handle.
pub fn foreground_handle() -> isize {
    // SAFETY: takes no arguments and only reads window-manager state.
    unsafe { GetForegroundWindow().0 as isize }
}

pub fn window_bounds(h: HWND, own: HWND) -> Option<(RECT, bool)> {
    use windows::Win32::Graphics::Dwm::{
        DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
    };
    unsafe {
        let mut cloaked = 0u32;
        if DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), 4).is_ok()
            && cloaked != 0
        {
            return None;
        }
        if h.0.is_null()
            || h == own
            || !IsWindowVisible(h).as_bool()
            || IsIconic(h).as_bool()
            || native_start_surface(h)
        {
            return None;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid == std::process::id() {
            return None;
        }
        let mut class = [0u16; 128];
        let len = GetClassNameW(h, &mut class).max(0) as usize;
        let class = String::from_utf16_lossy(&class[..len]);
        if matches!(
            class.as_str(),
            "Progman"
                | "WorkerW"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "MultitaskingViewFrame"
                | "TaskSwitcherWnd"
                | "XamlExplorerHostIslandWindow"
        ) {
            return None;
        }
        let mut r = RECT::default();
        if DwmGetWindowAttribute(
            h,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut r as *mut RECT).cast(),
            std::mem::size_of::<RECT>() as u32,
        )
        .is_err()
        {
            GetWindowRect(h, &mut r).ok()?;
        }
        (r.right > r.left && r.bottom > r.top).then(|| (r, IsZoomed(h).as_bool()))
    }
}
mod gaussian {
    use windows::core::{implement, Interface, Result, GUID, HSTRING, PCWSTR};
    use windows::Foundation::{IPropertyValue, PropertyValue};
    use windows::Graphics::Effects::{
        IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectSource_Impl, IGraphicsEffect_Impl,
    };
    use windows::Win32::Foundation::{E_BOUNDS, E_INVALIDARG};
    use windows::Win32::System::WinRT::Graphics::Direct2D::{
        IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl,
        GRAPHICS_EFFECT_PROPERTY_MAPPING,
    };
    use windows::UI::Composition::{
        CompositionEffectBrush, CompositionEffectSourceParameter, Compositor,
    };
    // From d2d1effects.h; the crate feature that has them is not enabled.
    const GAUSSIAN_BLUR: GUID = GUID::from_u128(0x1feb6d69_2fe6_4ac9_8c58_1d7f93e7a6a5);
    const COLOR_MATRIX: GUID = GUID::from_u128(0x921f03d6_641c_47df_852d_b4bb6153ae11);
    const BLEND: GUID = GUID::from_u128(0x81c5b77b_13f8_4cdd_ad20_c890547ac65d);
    const BLEND_MULTIPLY: u32 = 0;
    const BLEND_SCREEN: u32 = 1;
    const ALPHA_PREMULTIPLIED: u32 = 1;

    #[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
    struct Effect {
        id: GUID,
        properties: Vec<IPropertyValue>,
        sources: Vec<IGraphicsEffectSource>,
    }
    impl IGraphicsEffectSource_Impl for Effect_Impl {}
    impl IGraphicsEffect_Impl for Effect_Impl {
        fn Name(&self) -> Result<HSTRING> {
            Ok(HSTRING::new())
        }
        fn SetName(&self, _name: &HSTRING) -> Result<()> {
            Ok(())
        }
    }
    impl IGraphicsEffectD2D1Interop_Impl for Effect_Impl {
        fn GetEffectId(&self) -> Result<GUID> {
            Ok(self.id)
        }
        fn GetNamedPropertyMapping(
            &self,
            _name: &PCWSTR,
            _index: *mut u32,
            _mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING,
        ) -> Result<()> {
            Err(E_INVALIDARG.into())
        }
        fn GetPropertyCount(&self) -> Result<u32> {
            Ok(self.properties.len() as u32)
        }
        fn GetProperty(&self, index: u32) -> Result<IPropertyValue> {
            self.properties
                .get(index as usize)
                .cloned()
                .ok_or_else(|| E_BOUNDS.into())
        }
        fn GetSource(&self, index: u32) -> Result<IGraphicsEffectSource> {
            self.sources
                .get(index as usize)
                .cloned()
                .ok_or_else(|| E_BOUNDS.into())
        }
        fn GetSourceCount(&self) -> Result<u32> {
            Ok(self.sources.len() as u32)
        }
    }
    fn effect(
        id: GUID,
        properties: Vec<IPropertyValue>,
        sources: Vec<IGraphicsEffectSource>,
    ) -> Result<IGraphicsEffectSource> {
        let effect: IGraphicsEffect = Effect {
            id,
            properties,
            sources,
        }
        .into();
        effect.cast()
    }

    fn number(value: u32) -> Result<IPropertyValue> {
        PropertyValue::CreateUInt32(value)?.cast()
    }

    /// The blurred windows, held back at the end that would drown the text.
    pub(super) fn backdrop(
        compositor: &Compositor,
        sigma: f32,
        light: bool,
    ) -> Result<CompositionEffectBrush> {
        let name = windows::core::h!("backdrop");
        // Composition only accepts trees, so every use needs a blur of its own.
        let blur = || {
            effect(
                GAUSSIAN_BLUR,
                vec![
                    PropertyValue::CreateSingle(sigma)?.cast()?,
                    number(1)?,
                    number(0)?,
                ],
                vec![CompositionEffectSourceParameter::Create(name)?.cast()?],
            )
        };
        // Dark glass multiplies the blur by `1 - k * blur`; light glass does the
        // mirror image with a screen blend. Both keep the result opaque.
        let k = crate::dock_features::GLASS_KNEE;
        let (offset, mode) = if light {
            (k, BLEND_SCREEN)
        } else {
            (1.0, BLEND_MULTIPLY)
        };
        #[rustfmt::skip]
        let matrix = [
            -k, 0.0, 0.0, 0.0,
            0.0, -k, 0.0, 0.0,
            0.0, 0.0, -k, 0.0,
            0.0, 0.0, 0.0, 1.0,
            offset, offset, offset, 0.0,
        ];
        let limit = effect(
            COLOR_MATRIX,
            vec![
                PropertyValue::CreateSingleArray(&matrix)?.cast()?,
                number(ALPHA_PREMULTIPLIED)?,
                PropertyValue::CreateBoolean(true)?.cast()?,
            ],
            vec![blur()?],
        )?;
        let limited = effect(BLEND, vec![number(mode)?], vec![blur()?, limit])?;
        let brush = |graph: &IGraphicsEffectSource| -> Result<CompositionEffectBrush> {
            let effect: IGraphicsEffect = graph.cast()?;
            let brush = compositor.CreateEffectFactory(&effect)?.CreateBrush()?;
            brush.SetSourceParameter(name, &compositor.CreateHostBackdropBrush()?)?;
            Ok(brush)
        };
        brush(&limited).or_else(|e| {
            tracing::warn!("Glass without its brightness limit: {e}");
            brush(&blur()?)
        })
    }
}
/// Blurred backdrop drawn with Windows.UI.Composition. Unlike the DWM system
/// backdrop, which only follows a window region's bounding box, this one is
/// clipped to the real rounded shape with smooth edges.
struct CompositionGlass {
    // Dropping the target detaches the visuals from the window.
    _target: windows::UI::Composition::Desktop::DesktopWindowTarget,
    root: windows::UI::Composition::ContainerVisual,
    shape: windows::UI::Composition::CompositionRoundedRectangleGeometry,
    tint: windows::UI::Composition::CompositionColorBrush,
    compositor: windows::UI::Composition::Compositor,
    blur: windows::UI::Composition::SpriteVisual,
    blur_sigma: Option<f32>,
}

impl CompositionGlass {
    fn attach(
        h: HWND,
        wallpaper_share: f32,
        blur_sigma: Option<f32>,
    ) -> windows::core::Result<Self> {
        use windows::{
            core::Interface,
            Foundation::Numerics::Vector2,
            Win32::{
                Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_HOSTBACKDROPBRUSH},
                System::WinRT::{
                    Composition::ICompositorDesktopInterop, CreateDispatcherQueueController,
                    DispatcherQueueOptions, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT,
                },
            },
            UI::Composition::Compositor,
        };
        thread_local! {
            // A compositor needs a dispatcher queue on its thread for as long as
            // it lives. The window's existing message loop services it.
            static QUEUE: Option<windows::System::DispatcherQueueController> = unsafe {
                CreateDispatcherQueueController(DispatcherQueueOptions {
                    dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32,
                    threadType: DQTYPE_THREAD_CURRENT,
                    apartmentType: DQTAT_COM_NONE,
                })
            }
            .ok();
        }
        // An error here can mean the thread already has a queue, which is fine;
        // creating the compositor below is the real test.
        QUEUE.with(|_| {});
        let enable = BOOL::from(true);
        // SAFETY: `h` is a live window owned by this thread and `enable`
        // outlives the call.
        unsafe {
            DwmSetWindowAttribute(
                h,
                DWMWA_USE_HOSTBACKDROPBRUSH,
                (&enable as *const BOOL).cast(),
                std::mem::size_of::<BOOL>() as u32,
            )?;
        }
        let compositor = Compositor::new()?;
        let interop: ICompositorDesktopInterop = compositor.cast()?;
        // SAFETY: same window as above; the target is released before it.
        let target = unsafe { interop.CreateDesktopWindowTarget(h, false)? };
        let root = compositor.CreateContainerVisual()?;
        let shape = compositor.CreateRoundedRectangleGeometry()?;
        root.SetClip(&compositor.CreateGeometricClipWithGeometry(&shape)?)?;
        let tint = compositor.CreateColorBrush()?;
        let fill = Vector2 { X: 1.0, Y: 1.0 };
        let blur = compositor.CreateSpriteVisual()?;
        blur.SetRelativeSizeAdjustment(fill)?;
        if let Some(sigma) = blur_sigma {
            // `set_tint` replaces it when the theme is known to be light.
            blur.SetBrush(&gaussian::backdrop(&compositor, sigma, false)?)?;
        } else {
            blur.SetBrush(&compositor.CreateHostBackdropBrush()?)?;
        }
        let shade = compositor.CreateSpriteVisual()?;
        shade.SetRelativeSizeAdjustment(fill)?;
        shade.SetBrush(&tint)?;
        root.Children()?.InsertAtTop(&blur)?;
        // Not every setup offers the wallpaper; the glass works without it.
        if wallpaper_share > 0.0 {
            if let Ok(brush) = compositor.TryCreateBlurredWallpaperBackdropBrush() {
                let wallpaper = compositor.CreateSpriteVisual()?;
                wallpaper.SetRelativeSizeAdjustment(fill)?;
                wallpaper.SetBrush(&brush)?;
                wallpaper.SetOpacity(wallpaper_share)?;
                root.Children()?.InsertAtTop(&wallpaper)?;
            }
        }
        root.Children()?.InsertAtTop(&shade)?;
        target.SetRoot(&root)?;
        Ok(Self {
            _target: target,
            root,
            shape,
            tint,
            compositor,
            blur,
            blur_sigma,
        })
    }

    fn set_tint(&self, light: bool, strength: u8) -> windows::core::Result<()> {
        if let Some(sigma) = self.blur_sigma {
            self.blur
                .SetBrush(&gaussian::backdrop(&self.compositor, sigma, light)?)?;
        }
        let (r, g, b) = if light { (243, 246, 250) } else { (16, 18, 24) };
        self.tint.SetColor(windows::UI::Color {
            A: strength,
            R: r,
            G: g,
            B: b,
        })
    }

    fn set_opacity(&self, opacity: f32) -> windows::core::Result<()> {
        self.root.SetOpacity(opacity)
    }

    /// `shape` is the rounded rectangle (x, y, w, h) relative to the window. It
    /// may reach past the `w` by `h` window, which then cuts it off straight.
    fn set_shape(
        &self,
        w: i32,
        h: i32,
        shape: (i32, i32, i32, i32),
        diameter: i32,
    ) -> windows::core::Result<()> {
        use windows::Foundation::Numerics::Vector2;
        // Half a pixel inside, under the antialiased rim drawn by the renderer.
        let inset = 0.5;
        self.root.SetSize(Vector2 {
            X: w as f32,
            Y: h as f32,
        })?;
        self.shape.SetOffset(Vector2 {
            X: shape.0 as f32 + inset,
            Y: shape.1 as f32 + inset,
        })?;
        self.shape.SetSize(Vector2 {
            X: (shape.2 as f32 - 2.0 * inset).max(1.0),
            Y: (shape.3 as f32 - 2.0 * inset).max(1.0),
        })?;
        let radius = (diameter as f32 / 2.0 - inset).max(0.0);
        self.shape.SetCornerRadius(Vector2 {
            X: radius,
            Y: radius,
        })
    }
}

/// How much of the blurred wallpaper is mixed into the glass. A blurred dark app
/// is just dark, so without this the glass looked like a solid bar over one.
const WALLPAPER_SHARE: f32 = 0.5;

/// The dock and Control Center show only the windows behind them. Any wallpaper
/// mixed in tints neutral glass with its colour, whatever is behind.
pub const PANEL_WALLPAPER_SHARE: f32 = 0.0;

/// Tint over the blur behind panels, strong enough for small text.
pub const PANEL_TINT: u8 = 120;

/// x, y, width and height in physical pixels.
type Bounds = (i32, i32, i32, i32);

// A narrow, separate non-activating native surface for the dock and popups.
// DWM system backdrop (Desktop Acrylic) is documented on Win11 22H2+.
// Keeping it separate avoids applying DWM frame changes to the transparent
// eframe renderer or the shell. Older builds and failed HRESULTs use tint.
#[derive(Default)]
pub struct AcrylicBackdrop {
    /// Share of blurred wallpaper in the glass; unset means `WALLPAPER_SHARE`.
    wallpaper_share: Option<f32>,
    blur_sigma: Option<f32>,
    glass: Option<CompositionGlass>,
    hwnd: Option<HWND>,
    active: bool,
    unsupported: bool,
    last: Option<(Bounds, Bounds, i32, bool)>,
    /// Opacity requested by the owner; unset means fully visible.
    opacity: Option<f32>,
    configured_opacity: Option<f32>,
    /// Strength of the tint over the blur; unset means `PANEL_TINT`.
    tint: Option<u8>,
    configured_light: Option<(bool, u8)>,
    configured_region: Option<(i32, i32, Bounds, i32)>,
    retry_after: Option<std::time::Instant>,
}

unsafe extern "system" fn acrylic_wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        // DWM paints an inactive window's acrylic as a flat colour. This one is
        // never activated, so always report the active frame state.
        WM_NCACTIVATE => DefWindowProcW(h, m, WPARAM(1), l),
        _ => DefWindowProcW(h, m, w, l),
    }
}

impl AcrylicBackdrop {
    /// Glass whose blur of the windows behind it holds `share` of wallpaper.
    pub fn with_wallpaper(share: f32) -> Self {
        let mut backdrop = Self::default();
        backdrop.wallpaper_share = Some(share.clamp(0.0, 1.0));
        backdrop
    }
    pub fn set_blur_sigma(&mut self, sigma: Option<f32>) {
        let sigma = sigma.map(|s| s.clamp(0.0, 250.0));
        if self.blur_sigma != sigma {
            self.hide();
            self.glass = None;
            if let Some(h) = self.hwnd.take() {
                unsafe {
                    let _ = DestroyWindow(h);
                }
            }
            self.configured_opacity = None;
            self.configured_light = None;
            self.configured_region = None;
            self.retry_after = None;
            self.blur_sigma = sigma;
        }
    }
    pub fn active(&self) -> bool {
        self.active
    }
    /// Whether the glass can fade. The DWM fallback is only ever on or off.
    pub fn can_fade(&self) -> bool {
        self.glass.is_some()
    }
    /// Takes effect at the next `show`, together with its placement.
    pub fn set_opacity(&mut self, opacity: f32) {
        self.opacity = Some(opacity.clamp(0.0, 1.0));
    }
    /// Takes effect at the next `show`. Lower values show more behind the glass.
    pub fn set_tint(&mut self, strength: u8) {
        if self.tint != Some(strength) {
            self.tint = Some(strength);
            self.last = None;
        }
    }
    /// The renderer moved: place the glass behind it again at the next `show`
    /// instead of hiding it in between, which made it blink.
    pub fn restack(&mut self) {
        self.last = None;
    }
    /// Window another backdrop should sit under so both stay directly behind
    /// `renderer`: this surface when it is next in z-order, else `renderer`.
    pub fn stack_under(&self, renderer: HWND) -> HWND {
        self.hwnd
            .filter(|h| unsafe { GetWindow(renderer, GW_HWNDNEXT) }.ok() == Some(*h))
            .unwrap_or(renderer)
    }
    pub fn window(&self) -> Option<HWND> {
        self.hwnd
    }
    pub fn support_status(&self) -> Option<bool> {
        if self.unsupported {
            Some(false)
        } else if self.hwnd.is_some() {
            Some(true)
        } else {
            None
        }
    }

    /// `composed` windows have no bitmap of their own, only visuals.
    fn create(composed: bool) -> Option<HWND> {
        use windows::{
            core::w,
            Win32::{
                Graphics::Dwm::*, System::LibraryLoader::GetModuleHandleW, UI::Controls::MARGINS,
            },
        };
        static CLASS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        unsafe {
            if !DwmIsCompositionEnabled().ok()?.as_bool() {
                return None;
            }
            let module = GetModuleHandleW(None).ok()?;
            let instance = HINSTANCE(module.0);
            let class = w!("DesktopUI.ControlCenterAcrylic");
            if !*CLASS.get_or_init(|| {
                let wc = WNDCLASSW {
                    hInstance: instance,
                    lpszClassName: class,
                    lpfnWndProc: Some(acrylic_wndproc),
                    hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
                    ..Default::default()
                };
                RegisterClassW(&wc) != 0
            }) {
                return None;
            }

            // No owner: an owned window would always be above the dock.
            // Begin hidden and disabled; never subscribe to input.
            let h = CreateWindowExW(
                WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOPMOST
                    | if composed {
                        WS_EX_NOREDIRECTIONBITMAP
                    } else {
                        WINDOW_EX_STYLE(0)
                    },
                class,
                w!("DesktopUI Control Center backdrop"),
                WS_POPUP | WS_DISABLED,
                0,
                0,
                1,
                1,
                None,
                None,
                instance,
                None,
            )
            .ok()?;
            if composed {
                return Some(h);
            }
            let margins = MARGINS {
                cxLeftWidth: -1,
                cxRightWidth: -1,
                cyTopHeight: -1,
                cyBottomHeight: -1,
            };
            let kind = DWMSBT_TRANSIENTWINDOW;
            let accepted = DwmSetWindowAttribute(
                h,
                DWMWA_SYSTEMBACKDROP_TYPE,
                (&kind as *const DWM_SYSTEMBACKDROP_TYPE).cast(),
                std::mem::size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
            )
            .is_ok()
                && DwmExtendFrameIntoClientArea(h, &margins).is_ok();
            if !accepted {
                let _ = DestroyWindow(h);
                return None;
            }
            Some(h)
        }
    }

    /// Show behind the existing native renderer, restricted to exactly the
    /// popup bounds and matching the visual corner radius.
    pub fn show(
        &mut self,
        dock: HWND,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        diameter: i32,
        light: bool,
    ) -> bool {
        let bounds = (x, y, w, h);
        self.show_clipped(dock, bounds, bounds, diameter, light)
    }

    /// Like `show`, for a surface partly outside the screen: only `visible` is
    /// covered, while the rounded shape keeps the size and place of `full`.
    pub fn show_clipped(
        &mut self,
        dock: HWND,
        visible: Bounds,
        full: Bounds,
        diameter: i32,
        light: bool,
    ) -> bool {
        let (x, y, w, h) = visible;
        use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
        if self.unsupported || w < 1 || h < 1 {
            self.hide();
            return false;
        }
        if self
            .retry_after
            .is_some_and(|at| std::time::Instant::now() < at)
        {
            return false;
        }
        if self.hwnd.is_none() {
            if let Some(h) = Self::create(true) {
                match CompositionGlass::attach(
                    h,
                    self.wallpaper_share.unwrap_or(WALLPAPER_SHARE),
                    self.blur_sigma,
                ) {
                    Ok(glass) => {
                        self.glass = Some(glass);
                        self.hwnd = Some(h);
                    }
                    Err(e) => {
                        tracing::warn!("Composition backdrop unavailable, using DWM acrylic: {e}");
                        let _ = unsafe { DestroyWindow(h) };
                    }
                }
            }
            if self.hwnd.is_none() {
                self.hwnd = Self::create(false);
            }
            if self.hwnd.is_none() {
                self.unsupported = true;
                return false;
            }
        }
        let Some(backdrop) = self.hwnd else {
            return false;
        };
        let opacity = self.opacity.unwrap_or(1.0);
        if self.configured_opacity != Some(opacity) {
            if let Some(glass) = &self.glass {
                self.configured_opacity = glass.set_opacity(opacity).is_ok().then_some(opacity);
            }
        }
        let signature = (visible, full, diameter, light);
        // Opening a preview or menu can put another window between the renderer
        // and its glass. Place the glass again below without hiding it first,
        // which made the blur drop out; only a failed attempt falls back to tint.
        if self.active
            && self.last == Some(signature)
            && unsafe { GetWindow(dock, GW_HWNDNEXT) }.ok() == Some(backdrop)
        {
            return true;
        }
        // Move a visible backdrop in place. Hiding it for every step made the
        // glass flicker while the dock was magnifying or sliding.
        let tint = self.tint.unwrap_or(PANEL_TINT);
        if self.configured_light != Some((light, tint)) {
            let dark = BOOL::from(!light);
            let accepted = unsafe {
                DwmSetWindowAttribute(
                    backdrop,
                    DWMWA_USE_IMMERSIVE_DARK_MODE,
                    (&dark as *const BOOL).cast(),
                    std::mem::size_of::<BOOL>() as u32,
                )
                .is_ok()
            };
            let accepted = match &self.glass {
                Some(glass) => glass.set_tint(light, tint).is_ok(),
                None => accepted,
            };
            if accepted {
                self.configured_light = Some((light, tint));
            } else {
                self.configured_light = None;
            }
        }
        // Without composition, shape whatever part is visible, as before.
        let shape = if self.glass.is_some() {
            (full.0 - x, full.1 - y, full.2, full.3)
        } else {
            (0, 0, w, h)
        };
        let clipped = shape != (0, 0, w, h);
        let diameter = diameter.clamp(0, shape.2.min(shape.3).max(0));
        let region = (w, h, shape, diameter);
        if self.configured_region != Some(region) {
            let rounded = HitRegion {
                // Native regions have hard pixel corners. Keep them one pixel
                // inside, below the antialiased rim drawn by the renderer.
                bounds: (1, 1, (w - 1).max(2), (h - 1).max(2)),
                diameter: (diameter - 2).max(0),
            };
            // The composed surface is already clipped smoothly; its region only
            // has to keep clicks out of the corners, so let it sit wider.
            let rounded = if self.glass.is_some() {
                HitRegion {
                    bounds: (0, 0, w, h),
                    diameter: if clipped { 0 } else { (diameter - 4).max(0) },
                }
            } else {
                rounded
            };
            let shaped = self
                .glass
                .as_ref()
                .map_or(true, |glass| glass.set_shape(w, h, shape, diameter).is_ok());
            self.configured_region =
                (shaped && set_hit_regions(backdrop, &[rounded])).then_some(region);
        }
        if self.configured_light != Some((light, tint))
            || self.configured_region != Some(region)
            || unsafe { SetWindowPos(backdrop, dock, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW) }
                .is_err()
            || unsafe { GetWindow(dock, GW_HWNDNEXT) }.ok() != Some(backdrop)
        {
            self.hide();
            self.retry_after = Some(std::time::Instant::now() + std::time::Duration::from_secs(2));
            return false;
        }
        if !self.active {
            unsafe {
                let _ = SendMessageW(backdrop, WM_NCACTIVATE, WPARAM(1), LPARAM(0));
            }
        }
        self.retry_after = None;
        self.active = true;
        self.last = Some(signature);
        true
    }

    pub fn hide(&mut self) {
        if let Some(h) = self.hwnd {
            // Hide also on error paths even if the active flag was never set.
            if self.active || unsafe { IsWindowVisible(h).as_bool() } {
                unsafe {
                    let _ = ShowWindow(h, SW_HIDE);
                }
            }
        }
        self.active = false;
        self.last = None;
    }
}

impl Drop for AcrylicBackdrop {
    fn drop(&mut self) {
        self.hide();
        self.glass = None;
        if let Some(h) = self.hwnd.take() {
            unsafe {
                let _ = DestroyWindow(h);
            }
        }
    }
}

/// Glass behind one of the normal windows, such as Settings. The window keeps
/// its place among other applications and its glass follows right below it.
pub struct WindowGlass {
    backdrop: AcrylicBackdrop,
    prepared: Option<HWND>,
    rounded: Option<HWND>,
}

impl Default for WindowGlass {
    fn default() -> Self {
        Self {
            backdrop: AcrylicBackdrop::with_wallpaper(PANEL_WALLPAPER_SHARE),
            prepared: None,
            rounded: None,
        }
    }
}

impl WindowGlass {
    pub fn active(&self) -> bool {
        self.backdrop.active()
    }

    pub fn hide(&mut self) {
        self.backdrop.hide();
        self.prepared = None;
        self.rounded = None;
    }

    /// Returns whether the glass appeared or disappeared, so the owner repaints.
    pub fn follow(&mut self, title: &str, allowed: bool, light: bool) -> bool {
        let was_active = self.active();
        let window = owned_viewport(title);
        if window != self.rounded {
            if let Some(hwnd) = window {
                round_corners(hwnd);
            }
            self.rounded = window;
        }
        match window
            .filter(|_| allowed)
            .and_then(|h| Some((h, client_on_screen(h)?)))
        {
            Some((hwnd, r)) => {
                if self.prepared != Some(hwnd) {
                    enable_transparency(hwnd);
                    self.prepared = Some(hwnd);
                }
                self.backdrop.set_tint(crate::controls::QUICK_TINT);
                self.backdrop.set_opacity(crate::controls::QUICK_BLUR);
                self.backdrop
                    .set_blur_sigma(Some(crate::controls::QUICK_BLUR_SIGMA));
                // SAFETY: `hwnd` is a live window of this process.
                let (maximized, dpi) = unsafe {
                    (
                        IsZoomed(hwnd).as_bool(),
                        windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd),
                    )
                };
                // Windows rounds its windows by 8 DIPs unless they are maximized.
                let diameter = if maximized { 0 } else { (dpi * 16 / 96) as i32 };
                let visible = (r.left, r.top, r.right - r.left, r.bottom - r.top);
                // SAFETY: as above; `frame` is written before it is read.
                let mut frame = RECT::default();
                let captioned = unsafe { GetWindowRect(hwnd, &mut frame) }.is_ok()
                    && r.top - frame.top > diameter;
                // Below a caption the top corners of the client area are square.
                let above = if captioned { diameter } else { 0 };
                let full = (visible.0, visible.1 - above, visible.2, visible.3 + above);
                self.backdrop
                    .show_clipped(hwnd, visible, full, diameter, light);
            }
            None => self.backdrop.hide(),
        }
        was_active != self.active()
    }
}

/// Windows leaves a window without its own frame square unless it is asked.
fn round_corners(hwnd: HWND) {
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
        DWM_WINDOW_CORNER_PREFERENCE,
    };
    let round = DWMWCP_ROUND;
    // SAFETY: `hwnd` is a live window of this process and the attribute is read
    // from a local of the size that is passed.
    if let Err(e) = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&round as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
            std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        )
    } {
        tracing::warn!("Could not round a window's corners: {e}");
    }
}

/// Client area in screen pixels, if the window can be seen on this desktop.
fn client_on_screen(hwnd: HWND) -> Option<RECT> {
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    // SAFETY: `hwnd` is a live window of this process and every out pointer
    // refers to a local of the size that is passed.
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return None;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        let mut r = RECT::default();
        if cloaked != 0 || GetClientRect(hwnd, &mut r).is_err() {
            return None;
        }
        let mut origin = POINT::default();
        if !ClientToScreen(hwnd, &mut origin).as_bool() {
            return None;
        }
        Some(RECT {
            left: origin.x,
            top: origin.y,
            right: origin.x + r.right,
            bottom: origin.y + r.bottom,
        })
    }
}

/// Locate only a viewport belonging to this process. Titles are private to
/// DesktopUI; never move a similarly titled window belonging to another app.
pub fn owned_viewport(title: &str) -> Option<HWND> {
    use windows::core::PCWSTR;
    let title = crate::platform::wide(title);
    unsafe {
        let hwnd = FindWindowW(None, PCWSTR(title.as_ptr())).ok()?;
        let mut pid = 0;
        if hwnd.0.is_null()
            || GetWindowThreadProcessId(hwnd, Some(&mut pid)) == 0
            || pid != std::process::id()
        {
            return None;
        }
        Some(hwnd)
    }
}

pub fn place_if_changed(hwnd: HWND, desired: RECT) {
    // Cache successful geometry for a short interval, then verify against
    // Windows again to recover from external movement or an HWND reuse.
    thread_local! {
        static GEOMETRY: std::cell::RefCell<std::collections::HashMap<isize, (RECT, std::time::Instant)>> = Default::default();
    }
    let key = hwnd.0 as isize;
    if GEOMETRY.with(|cache| {
        cache.borrow().get(&key).is_some_and(|(rect, at)| {
            *rect == desired && at.elapsed() < std::time::Duration::from_millis(250)
        })
    }) {
        return;
    }
    let mut current = RECT::default();
    let same = unsafe { GetWindowRect(hwnd, &mut current) }.is_ok() && current == desired;
    if same
        || place(
            hwnd,
            desired.left,
            desired.top,
            desired.right - desired.left,
            desired.bottom - desired.top,
        )
    {
        GEOMETRY.with(|cache| {
            let mut cache = cache.borrow_mut();
            if cache.len() >= 64 {
                cache.clear();
            }
            cache.insert(key, (desired, std::time::Instant::now()));
        });
    } else {
        GEOMETRY.with(|cache| {
            cache.borrow_mut().remove(&key);
        });
    }
}
/// Where a minimized window was on screen, or None for one that is not a normal
/// window. `seen` is the last place it was observed; it is used when its size
/// matches, because Windows does not report where a snapped window was.
pub fn resting_bounds(window: isize, seen: Option<RECT>) -> Option<RECT> {
    let h = HWND(window as *mut std::ffi::c_void);
    let mut placement = WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: both structures carry their size and outlive the calls; a dead
    // window only makes them fail.
    unsafe {
        GetWindowPlacement(h, &mut placement).ok()?;
        let monitor = MonitorFromRect(&placement.rcNormalPosition, MONITOR_DEFAULTTONEAREST);
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return None;
        }
    }
    if let Some(seen) = seen {
        return Some(seen);
    }
    if placement.flags.contains(WPF_RESTORETOMAXIMIZED) {
        return Some(info.rcWork);
    }
    // Normal positions are relative to the work area, not the screen.
    let (dx, dy) = (
        info.rcWork.left - info.rcMonitor.left,
        info.rcWork.top - info.rcMonitor.top,
    );
    let r = placement.rcNormalPosition;
    Some(RECT {
        left: r.left + dx,
        top: r.top + dy,
        right: r.right + dx,
        bottom: r.bottom + dy,
    })
}

struct Flight {
    window: isize,
    thumbnail: isize,
    place: RECT,
    icon: RECT,
    opening: bool,
    started: std::time::Instant,
    duration: f32,
}

impl Drop for Flight {
    fn drop(&mut self) {
        // SAFETY: this flight registered the thumbnail and releases it once.
        unsafe {
            let _ = windows::Win32::Graphics::Dwm::DwmUnregisterThumbnail(self.thumbnail);
        }
    }
}

/// Windows gliding into and out of their dock icons. Each one is the live
/// picture DWM keeps of the window, drawn in a click-through overlay; nothing is
/// captured and the window itself is never moved or resized.
#[derive(Default)]
pub struct WindowMotion {
    hwnd: Option<HWND>,
    area: RECT,
    flights: Vec<Flight>,
}

impl WindowMotion {
    /// Enough for "minimize all" without filling the screen with pictures.
    const MOST: usize = 6;
    /// Keep the finished picture until the restored window has painted.
    const HOLD: f32 = 0.09;

    fn create() -> Option<HWND> {
        use windows::{core::w, Win32::System::LibraryLoader::GetModuleHandleW};
        static CLASS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        // SAFETY: the class belongs to DesktopUI; the disabled layered popup
        // neither accepts input nor takes focus. Windows owns the stock brush.
        unsafe {
            let module = GetModuleHandleW(None).ok()?;
            let instance = HINSTANCE(module.0);
            let class = w!("DesktopUI.WindowMotion");
            if !*CLASS.get_or_init(|| {
                RegisterClassW(&WNDCLASSW {
                    hInstance: instance,
                    lpfnWndProc: Some(acrylic_wndproc),
                    lpszClassName: class,
                    hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
                    ..Default::default()
                }) != 0
            }) {
                return None;
            }
            let h = CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOOLWINDOW
                    | WS_EX_TOPMOST,
                class,
                w!("DesktopUI Window Motion"),
                WS_POPUP | WS_DISABLED,
                0,
                0,
                1,
                1,
                None,
                None,
                instance,
                None,
            )
            .ok()?;
            // Black pixels are see-through, so only the pictures show.
            enable_transparency(h);
            if SetLayeredWindowAttributes(h, COLORREF(0), 255, LWA_ALPHA).is_err() {
                let _ = DestroyWindow(h);
                return None;
            }
            Some(h)
        }
    }

    /// Start a glide; false means nothing is shown and the caller should carry
    /// on without it. `seen` is the window's last known place, if any.
    pub fn begin(
        &mut self,
        window: isize,
        seen: Option<RECT>,
        icon: RECT,
        opening: bool,
        seconds: f32,
    ) -> bool {
        use windows::Win32::Graphics::Dwm::{DwmQueryThumbnailSourceSize, DwmRegisterThumbnail};
        self.flights.retain(|f| f.window != window);
        if self.flights.len() >= Self::MOST || icon.right <= icon.left || icon.bottom <= icon.top {
            return false;
        }
        if self.hwnd.is_none() {
            self.hwnd = Self::create();
        }
        let Some(h) = self.hwnd else {
            return false;
        };
        // SAFETY: the overlay is live; a dead source window makes this fail.
        let Ok(thumbnail) =
            (unsafe { DwmRegisterThumbnail(h, HWND(window as *mut std::ffi::c_void)) })
        else {
            return false;
        };
        let mut flight = Flight {
            window,
            thumbnail,
            place: RECT::default(),
            icon,
            opening,
            started: std::time::Instant::now(),
            duration: seconds.clamp(0.16, 0.8),
        };
        // SAFETY: the thumbnail was registered just above.
        let Ok(size) = (unsafe { DwmQueryThumbnailSourceSize(thumbnail) }) else {
            return false;
        };
        if size.cx <= 0 || size.cy <= 0 {
            return false;
        }
        let same_size = |r: &RECT| {
            (r.right - r.left - size.cx).abs() <= 2 && (r.bottom - r.top - size.cy).abs() <= 2
        };
        let Some(rest) = resting_bounds(window, seen.filter(same_size)) else {
            return false;
        };
        // The picture leaves out the invisible resize border at the sides and
        // bottom, so keep the top edge and centre it across.
        let left = (rest.left + rest.right - size.cx) / 2;
        flight.place = RECT {
            left,
            top: rest.top,
            right: left + size.cx,
            bottom: rest.top + size.cy,
        };
        let mut area = RECT::default();
        for r in self
            .flights
            .iter()
            .flat_map(|f| [f.place, f.icon])
            .chain([flight.place, icon])
        {
            let so_far = area;
            // SAFETY: plain rectangles owned by this function.
            unsafe {
                let _ = UnionRect(&mut area, &so_far, &r);
            }
        }
        self.area = area;
        self.flights.push(flight);
        // SAFETY: the overlay belongs to this object on the GUI thread.
        let shown = unsafe {
            SetWindowPos(
                h,
                HWND_TOPMOST,
                area.left,
                area.top,
                area.right - area.left,
                area.bottom - area.top,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
        }
        .is_ok();
        if !shown {
            self.hide();
            return false;
        }
        self.tick() && self.flying(window)
    }

    pub fn flying(&self, window: isize) -> bool {
        self.flights.iter().any(|f| f.window == window)
    }

    /// Whether a picture has reached the end of its way, or was never started.
    pub fn arrived(&self, window: isize) -> bool {
        !self
            .flights
            .iter()
            .any(|f| f.window == window && f.started.elapsed().as_secs_f32() < f.duration)
    }

    /// Draw the next frame. Returns whether anything is still moving.
    pub fn tick(&mut self) -> bool {
        use windows::Win32::Graphics::Dwm::{
            DwmUpdateThumbnailProperties, DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY,
            DWM_TNP_RECTDESTINATION, DWM_TNP_VISIBLE,
        };
        if self.flights.is_empty() {
            return false;
        }
        let area = self.area;
        self.flights.retain(|f| {
            let at = f.started.elapsed().as_secs_f32();
            let hold = if f.opening { Self::HOLD } else { 0.0 };
            if at >= f.duration + hold {
                return false;
            }
            let t = (at / f.duration).min(1.0);
            let t = if f.opening { 1.0 - t } else { t };
            let edges = |r: RECT| {
                [
                    (r.left - area.left) as f32,
                    (r.top - area.top) as f32,
                    (r.right - area.left) as f32,
                    (r.bottom - area.top) as f32,
                ]
            };
            let (r, opacity) = crate::dock_features::glide(edges(f.place), edges(f.icon), t);
            let (left, top) = (r[0].round() as i32, r[1].round() as i32);
            let properties = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_OPACITY | DWM_TNP_VISIBLE,
                rcDestination: RECT {
                    left,
                    top,
                    right: (r[2].round() as i32).max(left + 1),
                    bottom: (r[3].round() as i32).max(top + 1),
                },
                opacity: (opacity * 255.0).round() as u8,
                fVisible: BOOL(1),
                ..Default::default()
            };
            // SAFETY: the thumbnail stays registered for the life of `f`.
            unsafe { DwmUpdateThumbnailProperties(f.thumbnail, &properties) }.is_ok()
        });
        if self.flights.is_empty() {
            self.conceal();
        }
        !self.flights.is_empty()
    }

    pub fn hide(&mut self) {
        if !self.flights.is_empty() {
            self.flights.clear();
            self.conceal();
        }
    }

    fn conceal(&self) {
        if let Some(h) = self.hwnd {
            // SAFETY: the overlay belongs to this object.
            unsafe {
                let _ = ShowWindow(h, SW_HIDE);
            }
        }
    }
}

impl Drop for WindowMotion {
    fn drop(&mut self) {
        self.hide();
        if let Some(h) = self.hwnd.take() {
            // SAFETY: the overlay belongs to this object and is destroyed once.
            unsafe {
                let _ = DestroyWindow(h);
            }
        }
    }
}

/// Read the system-managed glass color. Windows may derive it from wallpaper;
/// no wallpaper file or display pixels are accessed by DesktopUI.
pub fn system_glass_color() -> Option<[u8; 3]> {
    use windows::Win32::Graphics::Dwm::DwmGetColorizationColor;
    let mut color = 0u32;
    let mut opaque = BOOL::default();
    unsafe {
        DwmGetColorizationColor(&mut color, &mut opaque).ok()?;
    }
    Some([(color >> 16) as u8, (color >> 8) as u8, color as u8])
}

#[cfg(test)]
#[path = "glass_tests.rs"]
pub(crate) mod glass_tests;
