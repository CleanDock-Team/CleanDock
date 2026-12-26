//! Read the current user's native taskbar pins so they can be copied to the dock.
//! Strictly read-only: Explorer's shortcut folder and pin list are never changed.
use super::shell_worker::{Reply, Request, Worker};
use crate::{settings::PinnedApp, types::LauncherEntry};
use anyhow::Context;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use windows::{
    core::w,
    Win32::{
        Foundation::ERROR_SUCCESS,
        System::{
            Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
            Registry::*,
        },
    },
};

const APPS_FOLDER: &str = "shell:AppsFolder\\";
const MAX_LIST: u32 = 1024 * 1024;
const MAX_SHORTCUTS: usize = 256;

#[derive(Debug, Default)]
pub(crate) struct Found {
    /// In taskbar order when Windows' own list could be read.
    pub pins: Vec<PinnedApp>,
    /// Pins that are listed but have no program DesktopUI can open.
    pub skipped: usize,
    /// Store apps could not be looked up, so some may be missing.
    pub store_unchecked: bool,
}

/// Blocking: call from a worker thread. `apps` may be empty before the first scan.
pub(crate) fn read(apps: Vec<LauncherEntry>) -> anyhow::Result<Found> {
    // SAFETY: this fresh worker thread owns its apartment, balanced below.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    let result = read_pins(apps);
    // SAFETY: balances the successful initialization above; no COM object outlives read_pins.
    unsafe { CoUninitialize() };
    result
}

fn read_pins(apps: Vec<LauncherEntry>) -> anyhow::Result<Found> {
    let root = dirs::config_dir()
        .context("Roaming application data is unavailable")?
        .join("Microsoft\\Internet Explorer\\Quick Launch\\User Pinned");
    let list = pin_list();
    let mut shortcuts = Vec::new();
    collect(&root.join("TaskBar"), &mut shortcuts);
    // Pins made from a running window can live here instead. The folder also
    // keeps other shortcuts, so it is only usable together with the pin list.
    if list.is_some() {
        if let Ok(folders) = std::fs::read_dir(root.join("ImplicitAppShortcuts")) {
            for folder in folders.flatten().take(MAX_SHORTCUTS) {
                collect(&folder.path(), &mut shortcuts);
            }
        }
    }
    anyhow::ensure!(
        list.is_some() || !shortcuts.is_empty(),
        "Windows did not return any taskbar pins"
    );

    let mut found = Found::default();
    let apps = if apps.is_empty() {
        match Worker::default().request(Request::Catalogue, Duration::from_secs(12)) {
            Some(Reply::Catalogue(apps, limited)) => {
                found.store_unchecked = limited;
                apps
            }
            _ => {
                found.store_unchecked = true;
                Vec::new()
            }
        }
    } else {
        apps
    };
    let store: Vec<_> = apps
        .iter()
        .filter(|app| store_id(&app.target).is_some())
        .collect();

    // Shortcut file names first, then Store application IDs.
    let names: Vec<String> = shortcuts
        .iter()
        .map(|path| file_name(path))
        .chain(store.iter().filter_map(|app| store_id(&app.target)))
        .collect();
    let order = match &list {
        Some(list) => listed(list, &names),
        None => (0..shortcuts.len()).collect(),
    };
    for index in order {
        let pin = match shortcuts.get(index) {
            Some(path) => from_shortcut(path, &apps),
            None => store.get(index - shortcuts.len()).map(|app| PinnedApp {
                name: app.name.clone(),
                path: app.target.clone(),
                args: String::new(),
            }),
        };
        match pin {
            Some(pin) => found.pins.push(pin),
            None => found.skipped += 1,
        }
    }
    Ok(found)
}

/// Explorer's ordered pin list. Its layout is undocumented, so it is only ever
/// searched for names that are already known, never parsed.
fn pin_list() -> Option<Vec<u8>> {
    let key = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Taskband");
    let value = w!("Favorites");
    let mut size = 0u32;
    // SAFETY: a null buffer asks for the size only.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            value,
            RRF_RT_REG_BINARY,
            None,
            None,
            Some(&mut size),
        )
    };
    if status != ERROR_SUCCESS || size == 0 || size > MAX_LIST {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    // SAFETY: `data` is writable for exactly `size` bytes for this call.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            value,
            RRF_RT_REG_BINARY,
            None,
            Some(data.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    data.truncate(size as usize);
    Some(data)
}

fn collect(folder: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    let mut paths: Vec<_> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
        })
        .collect();
    paths.sort();
    for path in paths {
        let name = file_name(&path);
        if out.len() < MAX_SHORTCUTS
            && !out.iter().any(|p| file_name(p).eq_ignore_ascii_case(&name))
        {
            out.push(path);
        }
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// The application ID of a packaged app's launcher target.
fn store_id(target: &Path) -> Option<String> {
    let target = target.to_string_lossy();
    let id = target.strip_prefix(APPS_FOLDER)?;
    id.contains('!').then(|| id.to_owned())
}

/// Indexes of the names found in `list`, in the order they first appear.
/// Longer names claim their bytes first, so "Studio.lnk" does not match inside
/// "Roblox Studio.lnk".
fn listed(list: &[u8], names: &[String]) -> Vec<usize> {
    let list = list.to_ascii_lowercase();
    let mut longest: Vec<usize> = (0..names.len()).collect();
    longest.sort_by_key(|&i| std::cmp::Reverse(names[i].len()));
    let mut claimed = vec![false; list.len()];
    let mut found = Vec::new();
    for index in longest {
        let needle: Vec<u8> = names[index]
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .map(|byte| byte.to_ascii_lowercase())
            .collect();
        if needle.is_empty() {
            continue;
        }
        let mut first = None;
        for (at, window) in list.windows(needle.len()).enumerate() {
            let range = at..at + needle.len();
            if window == needle && !claimed[range.clone()].contains(&true) {
                claimed[range].fill(true);
                first.get_or_insert(at);
            }
        }
        if let Some(at) = first {
            found.push((at, index));
        }
    }
    found.sort_unstable();
    found.into_iter().map(|(_, index)| index).collect()
}

fn from_shortcut(path: &Path, apps: &[LauncherEntry]) -> Option<PinnedApp> {
    let name = pin_name(&path.file_stem()?.to_string_lossy());
    if let Some((target, args)) = super::shell::resolve_lnk(path) {
        return target.is_file().then_some(PinnedApp {
            name,
            path: target,
            args,
        });
    }
    // File Explorer's own pin is a shell item without a file target. Use the
    // same path as the dock's default pin so it is not added twice.
    if name.eq_ignore_ascii_case("File Explorer") {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        return Some(PinnedApp {
            name,
            path: PathBuf::from(root).join("explorer.exe"),
            args: String::new(),
        });
    }
    let mut same = apps
        .iter()
        .filter(|app| app.name.eq_ignore_ascii_case(&name));
    let app = same.next()?;
    same.next().is_none().then(|| PinnedApp {
        name,
        path: app.target.clone(),
        args: app.args.clone(),
    })
}

/// Windows adds " (2)" to a repeated shortcut file. It is not part of the app's name.
fn pin_name(stem: &str) -> String {
    stem.strip_suffix(')')
        .and_then(|rest| rest.rsplit_once(" ("))
        .filter(|(name, number)| {
            !name.is_empty() && !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())
        })
        .map_or(stem, |(name, _)| name)
        .to_owned()
}

/// One sentence for the user about what an import did.
pub(crate) fn summary(added: usize, present: usize, found: &Found) -> String {
    let apps = |n: usize| if n == 1 { "app" } else { "apps" };
    let mut text = match (added, present) {
        (0, 0) => "No pinned apps were found on your Windows taskbar.".to_owned(),
        (0, _) => "Your pinned taskbar apps are already in the dock.".to_owned(),
        (_, 0) => format!("Added {added} pinned {} to the dock.", apps(added)),
        _ => format!(
            "Added {added} pinned {} to the dock. {present} already there.",
            apps(added)
        ),
    };
    if found.skipped > 0 {
        text.push_str(&format!(
            " Left out {} {} that could not be opened.",
            found.skipped,
            apps(found.skipped)
        ));
    }
    if found.store_unchecked {
        text.push_str(" Some Microsoft Store apps could not be checked. Try again in a moment.");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blob(parts: &[&str]) -> Vec<u8> {
        // An odd-length prefix: names are not aligned in the real list.
        let mut out = vec![7];
        for part in parts {
            out.extend(part.encode_utf16().flat_map(u16::to_le_bytes));
            out.extend([0, 0, 9]);
        }
        out
    }
    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn pins_follow_the_taskbar_order_and_stale_shortcuts_are_left_out() {
        let list = blob(&["Steam.lnk", "Vendor.App_x!App", "comet (2).lnk"]);
        let names = names(&[
            "Comet (2).lnk",
            "Comet.lnk",
            "Steam.lnk",
            "Vendor.App_x!App",
        ]);
        assert_eq!(listed(&list, &names), [2, 3, 0]);
    }

    #[test]
    fn a_name_inside_a_longer_name_is_not_a_pin() {
        let names = names(&["Studio.lnk", "Roblox Studio.lnk"]);
        assert_eq!(listed(&blob(&["Roblox Studio.lnk"]), &names), [1]);
        assert_eq!(
            listed(&blob(&["Roblox Studio.lnk", "Studio.lnk"]), &names),
            [1, 0]
        );
        assert!(listed(&[], &names).is_empty());
    }

    #[test]
    #[ignore = "reads this PC's own taskbar pins"]
    fn read_this_pcs_pins() {
        // SAFETY: this test thread owns its apartment until the process ends.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap() };
        let (apps, _) = crate::platform::launcher::read_catalogue();
        let found = read(apps).unwrap();
        for pin in &found.pins {
            println!("{} -> {} [{}]", pin.name, pin.path.display(), pin.args);
        }
        println!("skipped {}", found.skipped);
    }

    #[test]
    fn only_a_copy_number_is_removed_from_names() {
        assert_eq!(pin_name("Comet (2)"), "Comet");
        assert_eq!(pin_name("Tool (Beta)"), "Tool (Beta)");
        assert_eq!(pin_name("IntelliJ IDEA 2026.3"), "IntelliJ IDEA 2026.3");
        assert_eq!(pin_name(" (2)"), " (2)");
    }

    #[test]
    fn only_packaged_apps_have_a_store_id() {
        let id = |t: &str| store_id(Path::new(t));
        assert_eq!(
            id("shell:AppsFolder\\A.B_c!App").as_deref(),
            Some("A.B_c!App")
        );
        assert_eq!(id("shell:AppsFolder\\Valve.Steam.Client"), None);
        assert_eq!(id("C:\\Apps\\a!b.exe"), None);
    }

    #[test]
    fn summary_reports_what_happened() {
        let found = Found::default();
        assert_eq!(summary(1, 0, &found), "Added 1 pinned app to the dock.");
        assert!(summary(0, 3, &found).contains("already in the dock"));
        assert!(summary(0, 0, &found).starts_with("No pinned apps"));
        let partial = Found {
            store_unchecked: true,
            ..Default::default()
        };
        assert!(summary(2, 1, &partial).contains("Store"));
    }
}
