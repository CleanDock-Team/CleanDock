// ============================================================
// DesktopUI - Windows Platform Layer
//
// Central module for documented, supported Win32 functionality.
// Provides shared Windows utilities and process-level initialization.
// ============================================================

#![cfg(target_os = "windows")]

#[path = "system/activity.rs"]
pub(crate) mod activity;
#[path = "desktop/appbar.rs"]
pub mod appbar;
#[path = "desktop/appearance.rs"]
pub mod appearance;
#[path = "devices/audio.rs"]
pub mod audio;
#[path = "system/autostart.rs"]
pub mod autostart;
#[path = "devices/battery.rs"]
pub mod battery;
#[path = "devices/bluetooth.rs"]
pub mod bluetooth;
#[path = "devices/brightness.rs"]
pub mod brightness;
#[path = "devices/browser_media.rs"]
pub(crate) mod browser_media;
#[path = "desktop/clickaway.rs"]
pub mod clickaway;
#[path = "desktop/compatibility.rs"]
pub mod compatibility;
#[path = "system/file_search.rs"]
pub mod file_search;
#[path = "input/global_hotkeys.rs"]
mod global_hotkeys;
#[path = "system/health_monitor.rs"]
pub(crate) mod health_monitor;
#[path = "system/icons.rs"]
pub mod icons;
#[path = "desktop/launcher.rs"]
pub mod launcher;
#[path = "system/maintenance.rs"]
pub mod maintenance;
#[path = "devices/media.rs"]
pub mod media;
#[path = "desktop/menu.rs"]
pub mod menu;
#[path = "desktop/monitors.rs"]
pub mod monitors;
#[path = "devices/native_quick.rs"]
pub mod native_quick;
#[path = "devices/net.rs"]
pub mod net;
#[path = "system/notifications.rs"]
pub mod notifications;
#[path = "devices/power.rs"]
pub mod power;
#[path = "desktop/preview.rs"]
pub mod preview;
#[path = "system/process_metrics.rs"]
pub mod process_metrics;
#[path = "devices/radios.rs"]
pub mod radios;
#[path = "desktop/shell.rs"]
pub mod shell;
#[path = "system/shell_worker.rs"]
pub(crate) mod shell_worker;
#[path = "desktop/taskbar.rs"]
pub mod taskbar;
#[path = "desktop/taskbar_pins.rs"]
pub(crate) mod taskbar_pins;
#[path = "desktop/taskbar_visibility.rs"]
pub mod taskbar_visibility;
#[path = "desktop/theme.rs"]
pub mod theme;
#[path = "desktop/topbar_appbar.rs"]
pub mod topbar_appbar;
#[path = "desktop/widgets.rs"]
pub mod widgets;
#[path = "devices/wifi.rs"]
pub mod wifi;
#[path = "input/win_key.rs"]
pub mod win_key;
#[path = "desktop/winwatch.rs"]
pub mod winwatch;

use std::{
    ffi::OsStr,
    os::windows::ffi::OsStrExt,
    sync::atomic::{AtomicIsize, Ordering},
};

use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS},
        System::Threading::CreateMutexW,
    },
};

// ============================================================
// GLOBAL PLATFORM STATE
// ============================================================

/// Native Windows mutex handle.
///
/// Zero means the mutex has not been initialized.
/// The handle remains open for the lifetime of the process.
static LOW_RESOURCE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static POWER_SAVING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static PANEL_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_resource_mode(low: bool, panel_active: bool) {
    LOW_RESOURCE.store(low, Ordering::Relaxed);
    PANEL_ACTIVE.store(panel_active, Ordering::Relaxed);
}

pub(crate) fn constrained_resources() -> bool {
    LOW_RESOURCE.load(Ordering::Relaxed) || POWER_SAVING.load(Ordering::Relaxed)
}

pub fn set_power_saving(active: bool) {
    POWER_SAVING.store(active, Ordering::Relaxed);
}

/// Never use this for taskbar safety or input/reveal polling.
pub(super) fn resource_poll(
    active_secs: u64,
    idle_secs: u64,
    low_secs: u64,
) -> std::time::Duration {
    let secs = if PANEL_ACTIVE.load(Ordering::Relaxed) {
        active_secs
    } else if LOW_RESOURCE.load(Ordering::Relaxed) || POWER_SAVING.load(Ordering::Relaxed) {
        low_secs
    } else {
        idle_secs
    };
    std::time::Duration::from_secs(secs)
}

static INSTANCE_MUTEX: AtomicIsize = AtomicIsize::new(0);
static INSTANCE_INIT: std::sync::Mutex<()> = std::sync::Mutex::new(());

// ============================================================
// UTF-16 STRING UTILITIES
// ============================================================

/// Converts an OS string into a null-terminated UTF-16 buffer.
pub fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value
        .as_ref()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

// ============================================================
// SINGLE INSTANCE PROTECTION
// ============================================================

/// Prevents multiple DesktopUI instances from running simultaneously.
///
/// Returns:
/// - true: this process may continue starting.
/// - false: another DesktopUI instance already exists.
///
/// The mutex handle is retained until process termination.
pub fn single_instance() -> bool {
    // Serialize the check/create/store sequence so concurrent callers in the
    // same process cannot mistake their own newly created mutex for a rival.
    let _init = INSTANCE_INIT.lock().unwrap_or_else(|e| e.into_inner());
    // Avoid creating the mutex more than once in this process.
    if INSTANCE_MUTEX.load(Ordering::Acquire) != 0 {
        return true;
    }

    // Stable cross-version lock: the previous release must not run alongside DesktopUI.
    let mutex_name = wide("Local\\CleanDock.SingleInstance");

    unsafe {
        let handle = match CreateMutexW(None, true, PCWSTR(mutex_name.as_ptr())) {
            Ok(handle) => handle,
            Err(_) => {
                tracing::error!("Could not create single-instance lock");
                return false;
            }
        };

        // Windows reports whether the named mutex already existed.
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(handle);
            return false;
        }

        // Store the native handle as an integer.
        let raw_handle = handle.0 as isize;

        match INSTANCE_MUTEX.compare_exchange(0, raw_handle, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => {
                // Keep the handle open for the lifetime of DesktopUI.
                true
            }

            Err(_) => {
                // Another thread initialized the mutex first.
                let _ = CloseHandle(handle);
                true
            }
        }
    }
}
#[path = "desktop/dock_extras.rs"]
pub mod dock_extras;

// SetupMutex is held by the Inno installation engine throughout file
// replacement. Check existence without acquiring ownership or keeping a handle.
pub fn setup_active() -> bool {
    use windows::{
        core::{w, HRESULT},
        Win32::{
            Foundation::ERROR_FILE_NOT_FOUND,
            System::Threading::{OpenMutexW, SYNCHRONIZATION_ACCESS_RIGHTS},
        },
    };
    // SAFETY: constant name and documented SYNCHRONIZE access; close every
    // successfully opened handle. Permission errors conservatively block launch.
    unsafe {
        match OpenMutexW(
            SYNCHRONIZATION_ACCESS_RIGHTS(0x00100000),
            false,
            w!("Local\\CleanDock.Installing"),
        ) {
            Ok(handle) => {
                let _ = CloseHandle(handle);
                true
            }
            Err(error) => error.code() != HRESULT::from_win32(ERROR_FILE_NOT_FOUND.0),
        }
    }
}

/// Only unpackaged processes may use the standalone installer update path.
pub(crate) fn standalone_distribution() -> bool {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentPackageFullName(length: *mut u32, name: *mut u16) -> i32;
    }
    static STANDALONE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *STANDALONE.get_or_init(|| {
        let mut length = 0;
        // A null output buffer is documented for querying the required size.
        // APPMODEL_ERROR_NO_PACKAGE (15700) means there is no package identity.
        unsafe { GetCurrentPackageFullName(&mut length, std::ptr::null_mut()) == 15700 }
    })
}
