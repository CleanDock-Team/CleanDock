//! Launching, activating and closing windows; Explorer integration through ShellExecute.
use crate::platform::wide;
use std::{
    ffi::c_void,
    path::{Path, PathBuf},
};
use windows::{
    core::{w, Interface, PCWSTR},
    Win32::{
        Foundation::*,
        System::Com::*,
        UI::{Shell::*, WindowsAndMessaging::*},
    },
};

fn hw(h: isize) -> HWND {
    HWND(h as *mut c_void)
}

static CONFIRM_LIGHT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub(crate) fn set_confirmation_theme(light: bool) {
    CONFIRM_LIGHT.store(light, std::sync::atomic::Ordering::Relaxed);
}

extern "C" {
    fn cd_confirm_action(hwnd: HWND, title: *const u16, message: *const u16, light: i32) -> i32;
}

/// Deliberate user confirmation for operations that can disrupt unsaved work.
/// A failure to create the dialog is a denial, never implicit approval.
pub fn confirm_user_action(hwnd: HWND, title: &str, message: &str) -> bool {
    let _health_modal = crate::platform::health_monitor::modal();
    let title = wide(title);
    let message = wide(message);
    let light = CONFIRM_LIGHT.load(std::sync::atomic::Ordering::Relaxed);
    // Both strings remain valid for the synchronous, owner-modal dialog.
    unsafe { cd_confirm_action(hwnd, title.as_ptr(), message.as_ptr(), i32::from(light)) == 1 }
}

pub fn launch_elevated(path: &Path, args: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        path.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("exe")),
        "Only local executables can be elevated through DesktopUI."
    );
    let (_guard, _executable) = crate::protected_storage::open_read(path)?;
    let p = wide(path);
    let a = wide(args);
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("runas"),
            PCWSTR(p.as_ptr()),
            if args.is_empty() {
                PCWSTR::null()
            } else {
                PCWSTR(a.as_ptr())
            },
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    anyhow::ensure!(
        result.0 as isize > 32,
        "Administrator launch cancelled or denied."
    );
    Ok(())
}

pub fn open_uri(uri: &str) {
    let u = wide(uri);
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(u.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// Check the actual HWND owner, not the executable identity of a UWP frame's
/// child. A stale title is rejected too, rather than closing the wrong tab/window.
pub fn window_matches(window: &crate::types::AppWindow) -> bool {
    let hwnd = hw(window.hwnd);
    unsafe {
        let mut owner = 0;
        IsWindow(hwnd).as_bool()
            && window.owner_pid != 0
            && window.owner_thread != 0
            && GetWindowThreadProcessId(hwnd, Some(&mut owner)) == window.owner_thread
            && owner == window.owner_pid
            && super::winwatch::window_title(hwnd).as_deref() == Some(window.title.as_str())
    }
}

/// Read and change normal window geometry only. Never unmaximize or manipulate
/// elevated, stale, hidden or minimized windows behind the user's back.
pub fn normal_window_rect(window: &crate::types::AppWindow) -> Option<RECT> {
    if !window.current_desktop || !window_matches(window) {
        return None;
    }
    let h = hw(window.hwnd);
    // SAFETY: the identity just passed validation; the out RECT is initialized.
    unsafe {
        if IsIconic(h).as_bool() || IsZoomed(h).as_bool() || !IsWindowVisible(h).as_bool() {
            return None;
        }
        let mut rect = RECT::default();
        GetWindowRect(h, &mut rect).ok()?;
        (rect.right > rect.left && rect.bottom > rect.top).then_some(rect)
    }
}
pub fn place_normal_window(window: &crate::types::AppWindow, rect: RECT) -> bool {
    if normal_window_rect(window).is_none() || rect.right <= rect.left || rect.bottom <= rect.top {
        return false;
    }
    // No focus, Z-order, appbar or shell changes. Async avoids waiting on a hung app.
    unsafe {
        SetWindowPos(
            hw(window.hwnd),
            HWND::default(),
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
        )
        .is_ok()
    }
}
pub fn restore_window(window: &crate::types::AppWindow) {
    if window.current_desktop && window_matches(window) {
        let h = hw(window.hwnd);
        // Only restore minimized windows; a maximized window stays maximized.
        if unsafe { IsIconic(h).as_bool() } {
            let _ = unsafe { ShowWindowAsync(h, SW_RESTORE) };
        }
    } else {
        super::winwatch::refresh();
    }
}

pub fn activate_window(window: &crate::types::AppWindow) {
    if window_matches(window) {
        activate(window.hwnd);
    } else {
        super::winwatch::refresh();
    }
}
pub fn minimize_window(window: &crate::types::AppWindow) {
    if window_matches(window) {
        minimize(window.hwnd);
    } else {
        super::winwatch::refresh();
    }
}
/// Run `change` without Windows' own minimize/restore effect, because the dock
/// shows its own. The effect is switched back on straight after.
fn without_window_effect(hwnd: isize, change: impl FnOnce()) {
    use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_TRANSITIONS_FORCEDISABLED};
    let set = |off: bool| {
        let off = BOOL::from(off);
        // SAFETY: the attribute is a BOOL that lives for the whole call; a dead
        // window only makes the call fail, which leaves the normal effect.
        let _ = unsafe {
            DwmSetWindowAttribute(
                hw(hwnd),
                DWMWA_TRANSITIONS_FORCEDISABLED,
                (&off as *const BOOL).cast(),
                std::mem::size_of::<BOOL>() as u32,
            )
        };
    };
    set(true);
    change();
    set(false);
}
pub fn minimize_window_plainly(window: &crate::types::AppWindow) {
    without_window_effect(window.hwnd, || minimize_window(window));
}
pub fn activate_window_plainly(window: &crate::types::AppWindow) {
    without_window_effect(window.hwnd, || activate_window(window));
}
pub fn close_window(window: &crate::types::AppWindow) {
    if window_matches(window) {
        close(window.hwnd);
    } else {
        super::winwatch::refresh();
    }
}

pub fn activate(hwnd: isize) {
    unsafe {
        let h = hw(hwnd);
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        if !SetForegroundWindow(h).as_bool() {
            SwitchToThisWindow(h, true);
        }
    }
}

pub fn minimize(hwnd: isize) {
    unsafe {
        let _ = ShowWindow(hw(hwnd), SW_MINIMIZE);
    }
}

pub fn close(hwnd: isize) {
    unsafe {
        let _ = PostMessageW(hw(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

pub fn show_in_folder(path: &Path) {
    use std::os::windows::process::CommandExt;
    if !path.is_absolute()
        || path
            .to_string_lossy()
            .chars()
            .any(|c| c.is_control() || c == '"')
    {
        return;
    }
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    // raw_arg: Rust would otherwise quote the whole `/select,<path>` argument,
    // which Explorer does not parse as a select request when the path has spaces.
    let _ = std::process::Command::new(PathBuf::from(root).join("explorer.exe"))
        .raw_arg(format!("/select,\"{}\"", path.display()))
        .spawn();
}

pub fn properties(path: &Path) {
    let p = wide(path);
    unsafe {
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_INVOKEIDLIST,
            lpVerb: w!("properties"),
            lpFile: PCWSTR(p.as_ptr()),
            nShow: SW_SHOW.0,
            ..Default::default()
        };
        let _ = ShellExecuteExW(&mut info);
    }
}

/// Resolve a .lnk to its target (so dropped shortcuts match running exe paths).
pub fn resolve_lnk(lnk: &Path) -> Option<(PathBuf, String)> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = link.cast().ok()?;
        let w = wide(lnk);
        file.Load(PCWSTR(w.as_ptr()), STGM_READ).ok()?;
        let mut buf = [0u16; 1024];
        link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
        if n == 0 {
            return None;
        }
        let target = PathBuf::from(String::from_utf16_lossy(&buf[..n]));
        let mut ab = [0u16; 1024];
        let _ = link.GetArguments(&mut ab);
        let an = ab.iter().position(|&c| c == 0).unwrap_or(0);
        Some((target, String::from_utf16_lossy(&ab[..an])))
    }
}

/// Own one uniquely named per-user Startup shortcut. This is invoked ONLY
/// after the user selects a context menu action; no profile enables it silently.
pub fn set_app_startup(target: &Path, enable: bool) -> anyhow::Result<()> {
    use crate::protected_storage as storage;
    use sha2::{Digest, Sha256};
    use std::path::{Component, Prefix};
    anyhow::ensure!(
        target.is_absolute()
            && matches!(target.components().next(),
        Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
            && target
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe")),
        "Only local desktop executables are supported."
    );
    if enable {
        let (_guard, _file) = storage::open_read(target)
            .map_err(|e| anyhow::anyhow!("Choose a regular local executable: {e}"))?;
    }
    // This function runs on a fresh thread. Balance successful COM initialization.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    }
    let result = (|| -> anyhow::Result<()> {
        let startup = unsafe {
            let ptr = SHGetKnownFolderPath(&FOLDERID_Startup, KF_FLAG_DEFAULT, HANDLE::default())?;
            let result = ptr.to_string();
            CoTaskMemFree(Some(ptr.0 as *const _));
            PathBuf::from(result?)
        };
        let _startup_guard = storage::directory(&startup, false)?;
        let name = format!(
            "DesktopUI-App-{:x}.lnk",
            Sha256::digest(crate::types::key_of(target).as_bytes())
        );
        let path = startup.join(name);
        match storage::open_read(&path) {
            Ok((_guard, held)) => {
                let matching = resolve_lnk(&path).is_some_and(|(app, args)| {
                    crate::types::key_of(&app) == crate::types::key_of(target) && args.is_empty()
                });
                anyhow::ensure!(
                    matching,
                    "A different shortcut occupies this name; it was not changed."
                );
                drop(held);
                if !enable {
                    storage::remove_file(&path)?;
                }
                return Ok(());
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        if !enable {
            return Ok(());
        }
        let link: IShellLinkW =
            unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)? };
        let persist: IPersistFile = link.cast()?;
        let exe = wide(target);
        // Generate the Shell Link outside Startup. Only a validated, exclusive
        // copy is written to its final name; COM never overwrites a startup item.
        let staging = crate::settings::dir();
        let _staging_guard = storage::directory(&staging, true)?;
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let temporary = staging.join(format!("startup-link-{}-{nonce}.lnk", std::process::id()));
        storage::write_new(&temporary, b"")?;
        let filename = wide(&temporary);
        let result = (|| -> anyhow::Result<()> {
            unsafe {
                link.SetPath(PCWSTR(exe.as_ptr()))?;
                persist.Save(PCWSTR(filename.as_ptr()), true)?;
            }
            let verified = resolve_lnk(&temporary).is_some_and(|(app, args)| {
                crate::types::key_of(&app) == crate::types::key_of(target) && args.is_empty()
            });
            anyhow::ensure!(verified, "Windows did not save the expected startup target");
            let bytes = storage::read(&temporary, 1024 * 1024)?;
            storage::write_new(&path, &bytes)?;
            Ok(())
        })();
        if let Err(error) = storage::remove_file(&temporary) {
            tracing::warn!("Startup shortcut staging cleanup failed: {error}");
        }
        result?;
        Ok(())
    })();
    unsafe {
        CoUninitialize();
    }
    result
}

// Explicit user shortcuts to native shell surfaces. No shell hooks or keyboard monitoring.
pub fn shortcut(keys: &[u16]) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    let event = |key, flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(key),
                dwFlags: flags,
                dwExtraInfo: super::win_key::EXTRA_INFO,
                ..Default::default()
            },
        },
    };
    let mut inputs: Vec<INPUT> = keys
        .iter()
        .map(|&k| event(k, KEYBD_EVENT_FLAGS(0)))
        .collect();
    inputs.extend(keys.iter().rev().map(|&k| event(k, KEYEVENTF_KEYUP)));
    unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) as usize == inputs.len() }
}
