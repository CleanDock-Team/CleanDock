//! Local privacy controls, issue tracker links and indexed settings navigation.
use super::*;
use crate::controls::general_settings::shortcut_keycaps;
use std::time::{Duration, Instant};

pub(super) fn show(ui: &mut Ui, p: Palette, next: &mut Settings, out: &mut Vec<Command>) {
    let state = release_safety_state(ui.ctx());
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::hover());
        let (key, bytes) = tab_artwork(SettingsTab::Privacy, p);
        if !paint_embedded_icon(ui.painter(), rect, key, bytes) {
            glyph(ui.painter(), rect.center(), Icon::Shield, p.accent);
        }
        ui.heading("Privacy & Safety");
    });
    msg(ui, p, "Choose which Windows features DesktopUI may use. Changes to Windows still require confirmation.");
    settings_card(ui, p, "System permissions", |ui| {
        if next.mode == Mode::Replacement && ui.button("Revoke taskbar replacement").clicked() {
            next.mode = Mode::Floating;
        }
        resettable_detail_switch(
            ui,
            p,
            &mut next.top_bar_enabled,
            false,
            "TopBar integration",
            "Enable the optional desktop top bar.",
            Some(Icon::Window),
        );
        resettable_switch(
            ui,
            p,
            &mut next.shortcuts.enabled,
            false,
            "Global keyboard shortcuts",
        );
        resettable_switch(
            ui,
            p,
            &mut next.avoid_window_overlap,
            false,
            "Reserve Windows work area",
        );
        resettable_switch(
            ui,
            p,
            &mut next.window_placement_actions,
            false,
            "Window placement actions",
        );
        resettable_switch(
            ui,
            p,
            &mut next.startup_app_actions,
            false,
            "Startup application actions",
        );
        resettable_switch(
            ui,
            p,
            &mut next.stack_drop_copy,
            false,
            "Copy dropped files to folder stacks",
        );
        resettable_switch(
            ui,
            p,
            &mut next.file_drop_focus,
            false,
            "Focus apps on file drop",
        );
        resettable_switch(
            ui,
            p,
            &mut next.show_notification_badges,
            false,
            "Read notification badges",
        );
        if ui
            .add_enabled(
                next.show_notification_badges,
                Button::new("Request Windows notification permission"),
            )
            .clicked()
        {
            out.push(Command::NotificationAccess);
        }
        if ui.button("Manage Windows app permissions").clicked() {
            out.push(Command::Uri("ms-settings:privacy"));
        }
        if ui
            .button("Clear audio and brightness session permissions")
            .clicked()
        {
            out.push(Command::RevokeSessionPermissions);
        }
        msg(ui, p, "Turning off badges stops DesktopUI's use of notification data. Windows manages the underlying OS permission.");
    });
    settings_card(ui, p, "Accessibility", |ui| {
        resettable_detail_switch(
            ui,
            p,
            &mut next.high_contrast_settings,
            false,
            "High contrast settings",
            "Use strong text, borders, and selection contrast in Settings.",
            None,
        );
        resettable_switch(
            ui,
            p,
            &mut next.follow_windows_motion,
            true,
            "Follow Windows animation preference",
        );
        resettable_switch(
            ui,
            p,
            &mut next.reduced_motion,
            false,
            "Always reduce motion",
        );
        ui.label(if state.os_reduced_motion {
            "Windows animations are disabled."
        } else {
            "Windows has not requested reduced motion."
        });
        if ui
            .button(if state.presentation {
                "End presentation mode"
            } else {
                "Start presentation mode"
            })
            .clicked()
        {
            out.push(Command::TogglePresentation);
        }
        msg(ui, p, "Presentation mode lasts for this session. It hides notification badges, dock media and TopBar; it leaves navigation available.");
    });
    settings_card(ui, p, "System modification warnings", |ui| {
        ui.label("Required for protected actions");
        msg(
            ui,
            p,
            "Warnings cannot be disabled. Restoring Windows is always available.",
        );
    });
    settings_card(ui, p, "Protection & recovery", |ui| {
        resettable_switch(
            ui,
            p,
            &mut next.lock_dock_layout,
            false,
            "Lock dock arrangement",
        );
        ui.add_enabled_ui(next.mode != Mode::Replacement, |ui| {
            resettable_switch(
                ui,
                p,
                &mut next.emergency_restore,
                true,
                "Emergency restore shortcut",
            );
        });
        ui.label(match crate::platform::notifications::emergency_status() {
            1 => "Emergency shortcut registered",
            2 => "Shortcut unavailable — use Restore Windows Desktop below",
            _ => "Shortcut disabled or awaiting registration",
        });
        shortcut_keycaps(ui, p, &["Ctrl", "Alt", "Shift", "D"]);
        if ui.button("Restore Windows Desktop").clicked() {
            out.push(Command::Restore);
        }
        if ui.button("Restore last healthy layout…").clicked() {
            out.push(Command::RestoreRecoverySnapshot);
        }
        if ui
            .button(if state.paused {
                "Resume desktop integrations…"
            } else {
                "Pause desktop integrations"
            })
            .clicked()
        {
            out.push(Command::ToggleIntegrationPause);
        }
        msg(ui, p, "Pausing saves a safe floating layout. Resume is session-only and requires confirmation again.");
        resettable_switch(
            ui,
            p,
            &mut next.exit_on_unresponsive,
            false,
            "Exit DesktopUI after repeated responsiveness failures",
        );
        msg(ui, p, "A separate health check samples completed frames every five minutes. After one missed check, recovery is requested; optional exit after two missed checks lets the recovery watcher restore Windows. Normal inactivity is not a freeze.");
        ui.label(format!(
            "Consecutive missed health checks: {}",
            state.health_misses
        ));
        let compatibility = ui.ctx().data_mut(|d| {
            d.get_temp::<Compatibility>(Id::new("desktopui-compatibility"))
                .unwrap_or_default()
        });
        if compatibility.safe_mode {
            ui.label(
                RichText::new("Preferences protected for this session")
                    .strong()
                    .color(p.danger),
            );
            msg(ui, p, "Repeated unfinished startups, an explicit recovery launch, or an unreadable profile can temporarily limit system integrations. Your saved preferences will not be overwritten.");
        } else {
            msg(ui, p, "Normal Windows shutdowns do not trigger restricted preferences. Recovery journals remain active to restore the native taskbar after interruptions.");
        }
    });
    settings_card(ui, p, "Recently changed settings", |ui| {
        if state.history.is_empty() {
            msg(ui, p, "No preference edits in this session.");
        }
        for names in state.history.iter().take(5) {
            ui.label(names.iter().take(8).cloned().collect::<Vec<_>>().join(", "));
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    !state.history.is_empty() && state.preview_seconds.is_none(),
                    Button::new("Undo latest preference edit"),
                )
                .clicked()
            {
                out.push(Command::UndoPreferenceChange);
            }
            if ui.button("Clear change history").clicked() {
                out.push(Command::ClearPreferenceHistory);
            }
        });
        msg(ui, p, "Session-only history; values and personal file paths are not displayed. Undo does not grant system permissions.");
    });
    settings_card(ui, p, "Reset individual categories", |ui| {
        let defaults = Settings::default();
        if ui.button("Reset accessibility & motion").clicked() {
            next.follow_windows_motion = defaults.follow_windows_motion;
            next.reduced_motion = defaults.reduced_motion;
            next.high_contrast_settings = defaults.high_contrast_settings;
            next.animations = defaults.animations;
            next.animation_profile = defaults.animation_profile;
            next.animation_speed = defaults.animation_speed;
        }
        if ui.button("Reset dock visuals").clicked() {
            next.theme = defaults.theme;
            next.icon_size = defaults.icon_size;
            next.dock_size = defaults.dock_size;
            next.icon_spacing = defaults.icon_spacing;
            next.opacity = defaults.opacity;
            next.dock_roundness = defaults.dock_roundness;
            next.icon_shape = defaults.icon_shape;
            next.liquid_glass = defaults.liquid_glass;
            next.dock_style = defaults.dock_style;
        }
        if ui.button("Reset performance preferences").clicked() {
            next.low_resource_mode = defaults.low_resource_mode;
            next.performance_profile = defaults.performance_profile;
            next.suspend_inactive_displays = defaults.suspend_inactive_displays;
            next.adaptive_rendering = defaults.adaptive_rendering;
            next.adaptive_effects = defaults.adaptive_effects;
            next.gaming_optimization = defaults.gaming_optimization;
            next.battery_saver_mode = defaults.battery_saver_mode;
            next.frame_rate_limit = defaults.frame_rate_limit;
        }
        msg(ui, p, "Resets affect the named category only. Pins, system integrations and update settings are retained.");
    });
    settings_card(ui, p, "Local activity & search privacy", |ui| {
        resettable_switch(
            ui,
            p,
            &mut next.personal_file_search,
            true,
            "Allow personal filename search",
        );
        resettable_switch(
            ui,
            p,
            &mut next.show_recent_apps,
            false,
            "Remember recent applications",
        );
        resettable_switch(
            ui,
            p,
            &mut next.show_frequent_apps,
            false,
            "Track frequently used applications this session",
        );
        resettable_switch(
            ui,
            p,
            &mut next.notification_history,
            false,
            "Keep notification activity history",
        );
        if ui.button("Clear local activity").clicked() {
            out.push(Command::ClearLocalActivity);
        }
        msg(ui, p, "File indexing reads names and paths, not contents, and uses an in-memory cache. Clearing activity retains pinned apps and backups. Windows maintains its own activity separately.");
    });
    settings_card(ui, p, "Local storage & worker health", |ui| {
        ui.label(format!(
            "Inactive displays: {} · Session: {}",
            state.idle_displays,
            if state.idle_session { "Idle" } else { "Active" }
        ));
        ui.label(format!(
            "Icon texture estimate: {:.1} MiB",
            state.texture_bytes as f64 / 1048576.0
        ));
        ui.label(format!(
            "Icon disk cache (last maintenance): {:.1} MiB",
            crate::platform::icons::disk_bytes() as f64 / 1048576.0
        ));
        ui.label(format!(
            "Icon worker: {}",
            crate::platform::shell_worker::status(true)
        ));
        ui.label(format!(
            "Application catalogue worker: {}",
            crate::platform::shell_worker::status(false)
        ));
        ui.label(if state.settings_pending {
            "Settings writer: queued / saving"
        } else {
            "Settings writer: idle"
        });
        ui.label(
            RichText::new("Disk write protection active")
                .strong()
                .color(p.accent),
        );
        msg(ui, p, "Routine saves are coalesced (5 seconds between normal attempts, up to 12 per minute and 120 per hour). Icon cache writes are limited to 16 per 5 minutes. New taskbar changes have separate limits; emergency restoration is never rate-limited. One final shutdown save is reserved.");
        if ui.button("Clear icon cache").clicked() {
            out.push(Command::ClearIconCache);
        }
        msg(ui, p, "Only DesktopUI-owned icon cache files are removed. Visible icons may be recreated immediately.");
        if ui
            .add_enabled(
                !state.repair_pending,
                Button::new("Repair pinned shortcuts…"),
            )
            .clicked()
        {
            out.push(Command::RepairPinnedShortcuts);
        }
        msg(ui, p, "Only unique matching local executable paths are suggested. Review replacements before applying them.");
    });
    settings_card(ui, p, "System compatibility dashboard", |ui| {
        ui.label(format!(
            "Distribution: {}",
            if crate::platform::standalone_distribution() {
                "Standalone"
            } else {
                "Packaged"
            }
        ));
        ui.label(format!(
            "Remote session: {}",
            if state.remote {
                "Detected — conservative rendering"
            } else {
                "Not detected"
            }
        ));
        ui.label(format!(
            "Memory pressure: {}",
            if state.constrained_memory {
                "Constrained — smaller caches"
            } else {
                "Normal / unknown"
            }
        ));
        ui.label(format!(
            "Taskbar recovery journal: {}",
            if crate::platform::taskbar::recovery_pending() {
                "Present — preserve until restored"
            } else {
                "No pending recovery detected"
            }
        ));
        msg(ui, p, "Capability detection is not a guarantee of compatibility. See device and integration results below.");
    });
    settings_card(ui, p, "Known issues", |ui| {
        msg(ui, p, "Airplane mode and Night light may depend on the Windows build. Open the corresponding Windows Settings page when direct controls are unavailable.");
        msg(ui, p, "Other taskbar customization apps can conflict with Replacement mode. Use Floating mode if Explorer becomes unstable.");
        msg(ui, p, "Launcher indexing is bounded and may omit folders. If search hangs, close the launcher or use File Explorer.");
        msg(ui, p, "New Windows builds, multi-monitor layouts and sleep/wake require manual compatibility testing.");
        ui.hyperlink_to(
            "Current issue tracker",
            "https://github.com/DesktopUI-Team/DesktopUI/issues",
        );
    });
    settings_card(ui, p, "Configuration backups", |ui| {
        msg(ui, p, "Two integrity-checked recovery generations are created automatically when preferences change. Update backups are separate from recovery generations.");
        ui.horizontal_wrapped(|ui| {
            for (label, command) in [
                ("Create backup", Command::BackupPreferences),
                ("Restore manual backup…", Command::RestoreManualBackup),
                ("Restore update backup…", Command::RestoreBackup),
                ("Export preferences", Command::ExportProfile),
                ("Import preferences…", Command::ImportProfile),
            ] {
                if ui.button(label).clicked() {
                    out.push(command);
                }
            }
        });
        msg(ui, p, "Export saves DesktopUI-profile.toml in the preferences folder. Copy it to the same folder on another computer before importing. Review paths before sharing.");
    });
    settings_card(ui, p, "Application exclusions", |ui| {
        msg(ui, p, "Excluded applications are hidden from the dock and can be excluded from launcher results.");
        let id = Id::new("exclude-application-path");
        let mut path = ui
            .ctx()
            .data_mut(|d| d.get_temp::<String>(id).unwrap_or_default());
        ui.label("Application executable path");
        ui.add(
            TextEdit::singleline(&mut path)
                .hint_text(RichText::new(r"C:\Apps\Example.exe").color(p.muted))
                .char_limit(1024),
        );
        let app = PathBuf::from(path.trim());
        let valid = app.is_absolute()
            && app
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"));
        if ui
            .add_enabled(
                valid && next.app_rules.len() < 128,
                Button::new("Exclude application"),
            )
            .clicked()
        {
            let key = crate::types::key_of(&app);
            if let Some(rule) = next
                .app_rules
                .iter_mut()
                .find(|r| crate::types::key_of(&r.app) == key)
            {
                rule.hidden = true;
                rule.hide_from_launcher = true;
                rule.restore_window_on_open = false;
                rule.accept_files = false;
            } else {
                next.app_rules.push(crate::settings::AppRule {
                    app,
                    hidden: true,
                    hide_from_launcher: true,
                    ..Default::default()
                });
            }
            path.clear();
        }
        ui.ctx().data_mut(|d| d.insert_temp(id, path));
        let mut any = false;
        for rule in next.app_rules.iter_mut().filter(|r| r.hidden) {
            any = true;
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    rule.app
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                );
                if ui.button("Allow again").clicked() {
                    rule.hidden = false;
                    rule.hide_from_launcher = false;
                }
            });
        }
        if !any {
            msg(ui, p, "No excluded applications.");
        }
        if ui.button("Advanced application rules").clicked() {
            open_settings_link(ui.ctx(), SettingsTab::Appearance, DesktopPage::Contents);
            ui.ctx().data_mut(|d| {
                d.insert_temp(Id::new("setting-anchor"), "Application rules".to_owned())
            });
        }
    });
    settings_card(ui, p, "Diagnostic logging", |ui| {
        resettable_switch(
            ui,
            p,
            &mut next.diagnostic_logging,
            true,
            "Keep session diagnostic log",
        );
        msg(
            ui,
            p,
            "Only limited local categories are retained. No automatic crash uploads.",
        );
    });
    let open_metrics = ui.ctx().data_mut(|d| {
        d.get_temp::<String>(Id::new("setting-anchor"))
            .is_some_and(|s| s == "Performance dashboard")
    });
    let metrics = CollapsingHeader::new("Performance dashboard")
        .open(open_metrics.then_some(true))
        .show(ui, |ui| performance(ui, p));
    anchor(ui, &metrics.header_response, "Performance dashboard");
    if ui.button("Refresh desktop compatibility scan").clicked() {
        out.push(Command::RefreshCompatibility);
    }
    diagnostics_card(ui, p);
    settings_card(ui, p, "Standalone update recovery", |ui| {
        msg(ui, p, "Find the previous stable GitHub release. The installer still requires checksum verification and explicit approval. Older releases may not support your current profile.");
        if ui
            .add_enabled(
                crate::platform::standalone_distribution(),
                Button::new("Find previous stable release…"),
            )
            .clicked()
        {
            out.push(Command::FindRollback);
        }
    });
    settings_card(ui, p, "Privacy policy", |ui| {
        ui.hyperlink_to("Privacy Policy", "https://desktopui.1chenyip.dev/privacy");
        ui.hyperlink_to("Terms of Service", "https://desktopui.1chenyip.dev/terms");
        msg(ui, p, "Issue reporting opens GitHub in your browser. DesktopUI does not automatically upload reports or diagnostics.");
    });
}

#[derive(Clone)]
struct Measurements {
    at: Instant,
    sample: crate::platform::process_metrics::Sample,
    frames: u64,
    cpu: Option<f64>,
    fps: Option<f64>,
    events: u64,
    event_rate: Option<f64>,
    wakes: u64,
    wake_rate: Option<f64>,
    rising_samples: u8,
    baseline: usize,
    growth: i128,
    peak: usize,
    peak_handles: u32,
    peak_gdi: u32,
    handle_growth_samples: u8,
    gdi_growth_samples: u8,
}
fn performance(ui: &mut Ui, p: Palette) {
    let id = Id::new("process-dashboard");
    let now = Instant::now();
    let old = ui
        .ctx()
        .data_mut(|d| d.get_temp::<Measurements>(id))
        .filter(|s| now.duration_since(s.at) <= Duration::from_secs(10));
    let current = if old
        .as_ref()
        .is_none_or(|s| now.duration_since(s.at) >= Duration::from_secs(2))
    {
        crate::platform::process_metrics::sample().map(|sample| {
            let frames = crate::platform::process_metrics::frames();
            let events = crate::platform::process_metrics::events();
            let wakes = crate::platform::process_metrics::wake_requests();
            let seconds = old
                .as_ref()
                .map(|s| now.duration_since(s.at).as_secs_f64())
                .unwrap_or(0.0);
            let cores = std::thread::available_parallelism()
                .map(|v| v.get())
                .unwrap_or(1) as f64;
            let current = Measurements {
                at: now,
                sample,
                frames,
                events,
                wakes,
                wake_rate: old
                    .as_ref()
                    .filter(|_| seconds > 0.0)
                    .map(|s| wakes.saturating_sub(s.wakes) as f64 / seconds),
                peak_handles: old
                    .as_ref()
                    .map_or(0, |s| s.peak_handles)
                    .max(sample.handles.unwrap_or(0)),
                peak_gdi: old
                    .as_ref()
                    .map_or(0, |s| s.peak_gdi)
                    .max(sample.gdi.unwrap_or(0)),
                handle_growth_samples: old.as_ref().map_or(0, |s| {
                    if sample
                        .handles
                        .zip(s.sample.handles)
                        .is_some_and(|(a, b)| a > b)
                    {
                        s.handle_growth_samples.saturating_add(1)
                    } else {
                        0
                    }
                }),
                gdi_growth_samples: old.as_ref().map_or(0, |s| {
                    if sample.gdi.zip(s.sample.gdi).is_some_and(|(a, b)| a > b) {
                        s.gdi_growth_samples.saturating_add(1)
                    } else {
                        0
                    }
                }),
                event_rate: old
                    .as_ref()
                    .filter(|_| seconds > 0.0)
                    .map(|s| events.saturating_sub(s.events) as f64 / seconds),
                rising_samples: old
                    .as_ref()
                    .map(|s| {
                        if sample.resident > s.sample.resident {
                            s.rising_samples.saturating_add(1)
                        } else {
                            0
                        }
                    })
                    .unwrap_or(0),
                baseline: old
                    .as_ref()
                    .map(|s| {
                        if sample.resident > s.sample.resident {
                            s.baseline.min(s.sample.resident)
                        } else {
                            sample.resident
                        }
                    })
                    .unwrap_or(sample.resident),
                cpu: old.as_ref().filter(|_| seconds > 0.0).map(|s| {
                    (sample.cpu_100ns.saturating_sub(s.sample.cpu_100ns) as f64
                        / 10_000_000.0
                        / seconds
                        / cores
                        * 100.0)
                        .clamp(0.0, 100.0)
                }),
                fps: old
                    .as_ref()
                    .filter(|_| seconds > 0.0)
                    .map(|s| frames.saturating_sub(s.frames) as f64 / seconds),
                growth: old
                    .as_ref()
                    .map(|s| sample.resident as i128 - s.sample.resident as i128)
                    .unwrap_or(0),
                peak: old
                    .as_ref()
                    .map(|s| s.peak.max(sample.resident))
                    .unwrap_or(sample.resident),
            };
            ui.ctx().data_mut(|d| d.insert_temp(id, current.clone()));
            current
        })
    } else {
        old
    };
    if let Some(s) = current {
        let mib = |bytes: usize| bytes as f64 / 1048576.0;
        ui.label(format!(
            "Process CPU: {}",
            s.cpu
                .map(|v| format!("{v:.2}%"))
                .unwrap_or_else(|| "Sampling…".into())
        ));
        ui.label(format!(
            "Working set: {:.1} MiB · observed peak {:.1} MiB",
            mib(s.sample.resident),
            mib(s.peak)
        ));
        ui.label(format!(
            "Working set change since last sample: {:+.2} MiB",
            s.growth as f64 / 1048576.0
        ));
        ui.label(format!(
            "Dock UI updates/s: {}",
            s.fps
                .map(|v| format!("{v:.1}"))
                .unwrap_or_else(|| "Sampling…".into())
        ));
        ui.label(format!(
            "Background bus events/s: {}",
            s.event_rate
                .map(|v| format!("{v:.1}"))
                .unwrap_or_else(|| "Sampling…".into())
        ));
        ui.label(format!(
            "Bus-triggered repaint requests/s: {}",
            s.wake_rate
                .map(|v| format!("{v:.1}"))
                .unwrap_or_else(|| "Sampling…".into())
        ));
        let count = |v: Option<u32>| {
            v.map(|n| n.to_string())
                .unwrap_or_else(|| "Unavailable".into())
        };
        ui.label(format!(
            "Windows handles: {} · observed peak {}",
            count(s.sample.handles),
            s.peak_handles
        ));
        ui.label(format!(
            "GDI objects: {} · observed peak {}",
            count(s.sample.gdi),
            s.peak_gdi
        ));
        ui.label(format!("USER objects: {}", count(s.sample.user_objects)));
        if s.handle_growth_samples >= 5 || s.gdi_growth_samples >= 5 {
            ui.label(RichText::new("Sustained handle / graphics object growth detected. Investigate with a longer test; this is not proof of a leak.").color(p.danger));
        }
        if s.rising_samples >= 5 && s.sample.resident.saturating_sub(s.baseline) >= 32 * 1024 * 1024
        {
            ui.label(RichText::new("Sustained memory growth observed. Investigate with a longer profiling session.").color(p.danger));
        }
        msg(ui, p, "Working-set growth is a clue for profiling, not proof of a memory leak. CPU includes all threads of this process; UI updates are not GPU frame rate.");
    } else {
        msg(ui, p, "Windows process counters unavailable.");
    }
    ui.ctx().request_repaint_after(Duration::from_secs(2));
}

const ISSUE_TRACKER: &str = "https://github.com/DesktopUI-Team/DesktopUI/issues";

pub(super) fn issues(ui: &mut Ui, p: Palette) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(42.0, 42.0), Sense::hover());
        let (key, artwork) = tab_artwork(SettingsTab::Issues, p);
        if !paint_embedded_icon(ui.painter(), rect, key, artwork) {
            ui.painter().rect_filled(rect, 10.0, p.tile);
            glyph(ui.painter(), rect.center(), Icon::Clipboard, p.accent);
        }
        ui.vertical(|ui| {
            ui.label(RichText::new("Issues").size(24.0).strong().color(p.text));
            msg(
                ui,
                p,
                "Report a problem, check known issues, or request an improvement.",
            );
        });
    });
    ui.add_space(12.0);
    settings_card(ui, p, "GitHub issue tracker", |ui| {
        msg(ui, p, "Search existing issues first. If you cannot find your problem, choose the relevant issue template and create a new issue.");
        ui.hyperlink_to("Open GitHub Issues", ISSUE_TRACKER);
        ui.add(Label::new(RichText::new(ISSUE_TRACKER).color(p.muted).small()).wrap());
    });
    settings_card(ui, p, "Before reporting a bug", |ui| {
        ui.label(format!(
            "Installed app version: {}",
            env!("CARGO_PKG_VERSION")
        ));
        for tip in [
            "Include your Windows version and relevant display or system configuration.",
            "Describe the steps to reproduce the problem, expected behavior, and actual behavior.",
            "Include relevant error messages and screenshots only after reviewing them for private information.",
        ] {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("•").color(p.accent));
                ui.add(Label::new(tip).wrap());
            });
        }
        msg(ui, p, "GitHub issues are public. Never post passwords, tokens, personal information or private file paths. Nothing is sent automatically from DesktopUI.");
    });
    settings_card(ui, p, "Diagnostics and recovery", |ui| {
        msg(ui, p, "Use Privacy & Safety to review local diagnostics and recovery options before sharing a report.");
        if ui.button("Open Privacy & Safety").clicked() {
            open_settings_link(ui.ctx(), SettingsTab::Privacy, ());
        }
    });
}

pub(super) fn support(ui: &mut Ui, p: Palette) {
    settings_card(ui, p, "Help & Support", |ui| {
        ui.hyperlink_to("DesktopUI website", "https://desktopui.1chenyip.dev/");
        if !REPO.is_empty() {
            ui.hyperlink_to("Documentation", format!("https://github.com/{REPO}#readme"));
            ui.hyperlink_to("Known issues", format!("https://github.com/{REPO}/issues"));
        }
        for (label, tab) in [
            ("Issues & feature requests", SettingsTab::Issues),
            ("Recovery and diagnostics", SettingsTab::Privacy),
        ] {
            if ui.button(label).clicked() {
                open_settings_link(ui.ctx(), tab, ());
            }
        }
    });
}

// On every tab, offer individual setting results rather than only categories.
// Apply links on click; renderers scroll matching cards/controls into view.
struct Entry {
    tab: SettingsTab,
    route: &'static str,
    label: &'static str,
    anchor: &'static str,
}
const INDEX: &[Entry] = &[
    Entry {
        tab: SettingsTab::System,
        route: "Taskbar Integration",
        label: "Taskbar mode",
        anchor: "Taskbar mode",
    },
    Entry {
        tab: SettingsTab::System,
        route: "Taskbar Integration",
        label: "Prevent native taskbar edge reveal",
        anchor: "Prevent native taskbar edge reveal",
    },
    Entry {
        tab: SettingsTab::System,
        route: "Keyboard Shortcuts",
        label: "Keyboard shortcuts",
        anchor: "",
    },
    Entry {
        tab: SettingsTab::System,
        route: "Notifications",
        label: "App notification badges",
        anchor: "App notification badges",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock & Icons",
        label: "Icon size",
        anchor: "Icon shape and proportions",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock & Icons",
        label: "Dock size",
        anchor: "Icon shape and proportions",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Animations & Performance",
        label: "Performance profile",
        anchor: "Performance and animation",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Animations & Performance",
        label: "Suspend inactive displays",
        anchor: "Performance and animation",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Animations & Performance",
        label: "Low resource mode",
        anchor: "Performance and animation",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Position & Display",
        label: "Auto-hide dock",
        anchor: "Visibility and screen space",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Position & Display",
        label: "Fullscreen hide",
        anchor: "Visibility and screen space",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Position & Display",
        label: "Multi-monitor detection",
        anchor: "Connected displays",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Follow Windows animation preference",
        anchor: "Follow Windows animation preference",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Always reduce motion",
        anchor: "Always reduce motion",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Presentation mode",
        anchor: "Accessibility",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Pause desktop integrations",
        anchor: "Protection & recovery",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Exit DesktopUI after repeated responsiveness failures",
        anchor: "Exit DesktopUI after repeated responsiveness failures",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Clear icon cache",
        anchor: "Local storage & worker health",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Repair pinned shortcuts",
        anchor: "Local storage & worker health",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Disk write protection",
        anchor: "Local storage & worker health",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Worker health",
        anchor: "Local storage & worker health",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Recently changed settings",
        anchor: "Recently changed settings",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Reset individual categories",
        anchor: "Reset individual categories",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Allow personal filename search",
        anchor: "Allow personal filename search",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Clear local activity",
        anchor: "Local activity & search privacy",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "System compatibility dashboard",
        anchor: "System compatibility dashboard",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Known issues",
        anchor: "Known issues",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "High contrast settings",
        anchor: "High contrast settings",
    },
    Entry {
        tab: SettingsTab::About,
        route: "System information",
        label: "System information",
        anchor: "Device information",
    },
    Entry {
        tab: SettingsTab::About,
        route: "View application details",
        label: "Version and build",
        anchor: "Application",
    },
    Entry {
        tab: SettingsTab::System,
        route: "Notifications",
        label: "App notifications",
        anchor: "App notifications",
    },
    Entry {
        tab: SettingsTab::System,
        route: "Notifications",
        label: "Activity and attention",
        anchor: "Activity and attention",
    },
    Entry {
        tab: SettingsTab::System,
        route: "Startup & Maintenance",
        label: "Startup",
        anchor: "Startup",
    },
    Entry {
        tab: SettingsTab::System,
        route: "Startup & Maintenance",
        label: "Privacy & Safety",
        anchor: "Privacy & Safety",
    },
    Entry {
        tab: SettingsTab::System,
        route: "Startup & Maintenance",
        label: "Launch when I sign in",
        anchor: "Launch when I sign in",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Appearance",
        label: "Appearance",
        anchor: "Appearance",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Appearance",
        label: "Glass material",
        anchor: "Glass material",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Appearance",
        label: "Appearance presets",
        anchor: "Appearance presets",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Appearance",
        label: "Dock separators",
        anchor: "Dock separators",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Appearance",
        label: "Follow Windows accent",
        anchor: "Follow Windows accent",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Appearance",
        label: "Adjust transparency behind windows",
        anchor: "Adjust transparency behind windows",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Appearance",
        label: "Cursor-responsive glass highlights",
        anchor: "Cursor-responsive glass highlights",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock & Icons",
        label: "Icon shape and proportions",
        anchor: "Icon shape and proportions",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock & Icons",
        label: "Icon behavior",
        anchor: "Icon behavior",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock & Icons",
        label: "Indicators",
        anchor: "Indicators",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Appearance",
        label: "Custom color tint",
        anchor: "Custom color tint",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock & Icons",
        label: "Icon labels and gestures",
        anchor: "Icon labels and gestures",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock & Icons",
        label: "Icon appearance",
        anchor: "Icon appearance",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock & Icons",
        label: "Custom app icons",
        anchor: "Custom app icons",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock & Icons",
        label: "Middle-click opens another instance",
        anchor: "Middle-click opens another instance",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock & Icons",
        label: "Shift-click opens another instance",
        anchor: "Shift-click opens another instance",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock & Icons",
        label: "Scroll over app to cycle windows",
        anchor: "Scroll over app to cycle windows",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock & Icons",
        label: "Minimize application and other windows from app menu",
        anchor: "Minimize application and other windows from app menu",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock & Icons",
        label: "Soft icon shadows",
        anchor: "Soft icon shadows",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock & Icons",
        label: "Magnification falloff",
        anchor: "Magnification falloff",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Animations & Performance",
        label: "Display-aware rendering",
        anchor: "Display-aware rendering",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Animations & Performance",
        label: "Motion details",
        anchor: "Motion details",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Animations & Performance",
        label: "Performance and animation",
        anchor: "Performance and animation",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Animations & Performance",
        label: "Adaptive refresh rate",
        anchor: "Adaptive refresh rate",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Animations & Performance",
        label: "Limit effects to 30 FPS on battery saver or low-resource mode",
        anchor: "Limit effects to 30 FPS on battery saver or low-resource mode",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Animations & Performance",
        label: "Elastic hover magnification",
        anchor: "Elastic hover magnification",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Animations & Performance",
        label: "Animate new icons",
        anchor: "Animate new icons",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Animations & Performance",
        label: "Animate departing icons",
        anchor: "Animate departing icons",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Animations & Performance",
        label: "Smooth reordering and overflow scrolling",
        anchor: "Smooth reordering and overflow scrolling",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Animations & Performance",
        label: "Animate dock reveal",
        anchor: "Animate dock reveal",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Animations & Performance",
        label: "Fade icon labels",
        anchor: "Fade icon labels",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Animations & Performance",
        label: "Fade running indicators",
        anchor: "Fade running indicators",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Animations & Performance",
        label: "Animate new notification badges",
        anchor: "Animate new notification badges",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Animations & Performance",
        label: "Focus profile",
        anchor: "Focus profile",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Animations & Performance",
        label: "Animation level",
        anchor: "Animation level",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock Items",
        label: "Window and workspace actions",
        anchor: "Window and workspace actions",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock Items",
        label: "Folder stacks",
        anchor: "Folder stacks",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock Items",
        label: "Pinning and application behavior",
        anchor: "Pinning and application behavior",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock Items",
        label: "Applications and dock items",
        anchor: "Applications and dock items",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock Items",
        label: "Application rules",
        anchor: "Application rules",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock Items",
        label: "Virtual desktops and tray",
        anchor: "Virtual desktops and tray",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock Items",
        label: "Indicators & status",
        anchor: "Indicators & status",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock Items",
        label: "Restore and minimize app windows together",
        anchor: "Restore and minimize app windows together",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock Items",
        label: "Window placement actions",
        anchor: "Window placement actions",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock Items",
        label: "Previous and next virtual desktop in dock menus",
        anchor: "Previous and next virtual desktop in dock menus",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock Items",
        label: "Remember running application order",
        anchor: "Remember running application order",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock Items",
        label: "Minimized window limit",
        anchor: "Minimized window limit",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock Items",
        label: "Minimized window tiles",
        anchor: "Minimized window tiles",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock Items",
        label: "Show Downloads stack",
        anchor: "Show Downloads stack",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock Items",
        label: "Sort folders by",
        anchor: "Sort folders by",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock Items",
        label: "Grid columns",
        anchor: "Grid columns",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock Items",
        label: "Show file-type icons",
        anchor: "Show file-type icons",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock Items",
        label: "Copy dropped files to folder stacks",
        anchor: "Copy dropped files to folder stacks",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock Items",
        label: "Import pinned apps from Windows taskbar",
        anchor: "Import pinned apps from Windows taskbar",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock Items",
        label: "Temporary pins (until DesktopUI exits)",
        anchor: "Temporary pins (until DesktopUI exits)",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock Items",
        label: "Undo last unpin from dock menu",
        anchor: "Undo last unpin from dock menu",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock Items",
        label: "Frequently used applications",
        anchor: "Frequently used applications",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock Items",
        label: "Bring compatible app forward when hovering a dropped file",
        anchor: "Bring compatible app forward when hovering a dropped file",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock Items",
        label: "Folder stack layout",
        anchor: "Folder stack layout",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "App Launcher",
        label: "Additional search sources",
        anchor: "Additional search sources",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "App Launcher",
        label: "Search and quick actions",
        anchor: "Search and quick actions",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "App Launcher",
        label: "Search preferences",
        anchor: "Search preferences",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "App Launcher",
        label: "Search DesktopUI settings",
        anchor: "Search DesktopUI settings",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "App Launcher",
        label: "Search Windows settings",
        anchor: "Search Windows settings",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "App Launcher",
        label: "Prioritize recent apps in launcher",
        anchor: "Prioritize recent apps in launcher",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "App Launcher",
        label: "Group apps by installation type",
        anchor: "Group apps by installation type",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Position & Display",
        label: "Edge spacing",
        anchor: "Edge spacing",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Position & Display",
        label: "Connected displays",
        anchor: "Connected displays",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Position & Display",
        label: "Multiple displays",
        anchor: "Multiple displays",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Position & Display",
        label: "Visibility and screen space",
        anchor: "Visibility and screen space",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Position & Display",
        label: "Screen placement",
        anchor: "Screen placement",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Position & Display",
        label: "Dock visibility",
        anchor: "Dock visibility",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock Items",
        label: "Hide this application from the dock",
        anchor: "Application rules",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock Items",
        label: "Separator before app",
        anchor: "Application rules",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock Items",
        label: "Show shortcut in system tray",
        anchor: "Application rules",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock Items",
        label: "Open dropped files with this app",
        anchor: "Application rules",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock Items",
        label: "Exclude from launcher app results",
        anchor: "Application rules",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Dock Items",
        label: "Restore saved position for new windows",
        anchor: "Application rules",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Topbar",
        label: "Rendering & Compatibility",
        anchor: "Rendering & Compatibility",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Topbar",
        label: "Visibility & displays",
        anchor: "Visibility & displays",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Topbar",
        label: "Menu items",
        anchor: "Menu items",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Topbar",
        label: "Date & time",
        anchor: "Date & time",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Topbar",
        label: "Native rendering engine (Beta)",
        anchor: "Native rendering engine (Beta)",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Topbar",
        label: "Enable TopBar",
        anchor: "Enable TopBar",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Topbar",
        label: "Show on all configured dock displays",
        anchor: "Show on all configured dock displays",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Topbar",
        label: "Stay visible above applications",
        anchor: "Stay visible above applications",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Topbar",
        label: "Show over full-screen applications",
        anchor: "Show over full-screen applications",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Topbar",
        label: "File Explorer",
        anchor: "File Explorer",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Topbar",
        label: "Media playback",
        anchor: "Media playback",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Topbar",
        label: "Internet and Wi-Fi",
        anchor: "Internet and Wi-Fi",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Topbar",
        label: "Battery",
        anchor: "Battery",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Topbar",
        label: "Search launcher",
        anchor: "Search launcher",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Topbar",
        label: "Date",
        anchor: "Date",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Topbar",
        label: "Time",
        anchor: "Time",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Topbar",
        label: "24-hour clock",
        anchor: "24-hour clock",
    },
    Entry {
        tab: SettingsTab::Appearance,
        route: "Topbar",
        label: "Show separators",
        anchor: "Show separators",
    },
    Entry {
        tab: SettingsTab::ControlCenter,
        route: "Control Center",
        label: "Quick controls",
        anchor: "Quick controls",
    },
    Entry {
        tab: SettingsTab::ControlCenter,
        route: "Control Center",
        label: "Media",
        anchor: "Media",
    },
    Entry {
        tab: SettingsTab::ControlCenter,
        route: "Control Center",
        label: "Appearance",
        anchor: "Appearance",
    },
    Entry {
        tab: SettingsTab::ControlCenter,
        route: "Control Center",
        label: "Airplane mode",
        anchor: "Airplane mode",
    },
    Entry {
        tab: SettingsTab::ControlCenter,
        route: "Control Center",
        label: "Night light",
        anchor: "Night light",
    },
    Entry {
        tab: SettingsTab::ControlCenter,
        route: "Control Center",
        label: "Display brightness",
        anchor: "Display brightness",
    },
    Entry {
        tab: SettingsTab::ControlCenter,
        route: "Control Center",
        label: "Sound and audio output",
        anchor: "Sound and audio output",
    },
    Entry {
        tab: SettingsTab::ControlCenter,
        route: "Control Center",
        label: "Always show media controls",
        anchor: "Always show media controls",
    },
    Entry {
        tab: SettingsTab::ControlCenter,
        route: "Control Center",
        label: "Frosted glass for Control Center and notifications",
        anchor: "Frosted glass for Control Center and notifications",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "System permissions",
        anchor: "System permissions",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "System modification warnings",
        anchor: "System modification warnings",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Protection & recovery",
        anchor: "Protection & recovery",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Configuration backups",
        anchor: "Configuration backups",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Application exclusions",
        anchor: "Application exclusions",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Diagnostic logging",
        anchor: "Diagnostic logging",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Standalone update recovery",
        anchor: "Standalone update recovery",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Privacy policy",
        anchor: "Privacy policy",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Compatibility",
        anchor: "Compatibility",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Diagnostics & support",
        anchor: "Diagnostics & support",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "TopBar integration",
        anchor: "TopBar integration",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Global keyboard shortcuts",
        anchor: "Global keyboard shortcuts",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Reserve Windows work area",
        anchor: "Reserve Windows work area",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Window placement actions",
        anchor: "Window placement actions",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Startup application actions",
        anchor: "Startup application actions",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Copy dropped files to folder stacks",
        anchor: "Copy dropped files to folder stacks",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Focus apps on file drop",
        anchor: "Focus apps on file drop",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Read notification badges",
        anchor: "Read notification badges",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Restore Windows Desktop",
        anchor: "Protection & recovery",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Export preferences",
        anchor: "Configuration backups",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Import preferences",
        anchor: "Configuration backups",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Create backup",
        anchor: "Configuration backups",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Restore update backup",
        anchor: "Configuration backups",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Performance dashboard",
        anchor: "Performance dashboard",
    },
    Entry {
        tab: SettingsTab::Privacy,
        route: "Privacy & Safety",
        label: "Export diagnostics",
        anchor: "Diagnostics & support",
    },
    Entry {
        tab: SettingsTab::Updates,
        route: "Check for Updates",
        label: "Check for updates",
        anchor: "Check for updates",
    },
    Entry {
        tab: SettingsTab::Updates,
        route: "Manage update preferences",
        label: "Update preferences",
        anchor: "Update preferences",
    },
    Entry {
        tab: SettingsTab::Updates,
        route: "What's new",
        label: "What's new",
        anchor: "What's new",
    },
    Entry {
        tab: SettingsTab::Issues,
        route: "Issues",
        label: "Report a bug",
        anchor: "GitHub issue tracker",
    },
    Entry {
        tab: SettingsTab::Issues,
        route: "Issues",
        label: "Feature requests",
        anchor: "GitHub issue tracker",
    },
    Entry {
        tab: SettingsTab::Issues,
        route: "Issues",
        label: "Before reporting a bug",
        anchor: "Before reporting a bug",
    },
    Entry {
        tab: SettingsTab::About,
        route: "Help & Support",
        label: "Help & Support",
        anchor: "Help & Support",
    },
];

pub(super) fn search(ui: &mut Ui, p: Palette, tab: &mut SettingsTab) {
    let id = Id::new("individual-settings-search");
    let mut query = ui
        .ctx()
        .data_mut(|d| d.get_temp::<String>(id).unwrap_or_default());
    ui.add(
        TextEdit::singleline(&mut query)
            .hint_text(RichText::new("Find an individual setting…").color(p.muted))
            .desired_width(f32::INFINITY)
            .char_limit(100),
    );
    let words = query.to_lowercase();
    if !words.trim().is_empty() {
        let mut found = 0;
        let mut results: Vec<_> = INDEX
            .iter()
            .filter(|e| {
                let text = format!("{} {} {}", e.label, e.route, e.tab.label()).to_lowercase();
                words.split_whitespace().all(|w| text.contains(w))
            })
            .collect();
        results.sort_by_key(|entry| {
            let name = entry.label.to_lowercase();
            if name == words {
                0
            } else if name.starts_with(&words) {
                1
            } else if name.contains(&words) {
                2
            } else {
                3
            }
        });
        results.dedup_by_key(|entry| (entry.tab, entry.route, entry.label));
        for entry in results
            .into_iter()
            .take(if ui.available_height() < 420.0 { 3 } else { 7 })
        {
            found += 1;
            if ui
                .button(format!(
                    "{}  ·  {} / {}",
                    entry.label,
                    entry.tab.label(),
                    entry.route
                ))
                .clicked()
            {
                *tab = entry.tab;
                route_settings_search(ui.ctx(), entry.tab, entry.route);
                ui.ctx().data_mut(|d| {
                    d.insert_temp(Id::new("setting-anchor"), entry.anchor.to_owned())
                });
                query.clear();
                break;
            }
        }
        if found == 0 {
            msg(ui, p, "No matching settings. Try a shorter search.");
        }
    }
    ui.ctx().data_mut(|d| d.insert_temp(id, query));
}

pub(super) fn anchor(ui: &Ui, response: &Response, name: &str) {
    let id = Id::new("setting-anchor");
    let hit = ui.ctx().data_mut(|d| {
        if d.get_temp::<String>(id)
            .is_some_and(|target| target.eq_ignore_ascii_case(name))
        {
            d.remove::<String>(id);
            true
        } else {
            false
        }
    });
    if hit {
        response.scroll_to_me(Some(Align::Center));
        ui.painter().rect_stroke(
            response.rect.expand(2.0),
            3.0,
            Stroke::new(1.5_f32, ui.visuals().selection.stroke.color),
        );
    }
}
