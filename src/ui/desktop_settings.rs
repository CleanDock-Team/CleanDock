//! Desktop & Dock settings and live appearance preview.
use super::*;

/// Reset only the appearance-related fields, leaving everything else intact.
pub(super) fn reset_appearance(next: &mut Settings) {
    let d = Settings::default();
    next.theme = d.theme;
    next.top_bar_enabled = d.top_bar_enabled;
    next.top_bar_native_beta = d.top_bar_native_beta;
    next.top_bar_desktop_only = d.top_bar_desktop_only;
    next.top_bar_file = d.top_bar_file;
    next.top_bar_media = d.top_bar_media;
    next.media_on_topbar = d.media_on_topbar;
    next.top_bar_wifi = d.top_bar_wifi;
    next.top_bar_battery = d.top_bar_battery;
    next.top_bar_battery_percent = d.top_bar_battery_percent;
    next.top_bar_battery_percent_inside = d.top_bar_battery_percent_inside;
    next.top_bar_search = d.top_bar_search;
    next.top_bar_date = d.top_bar_date;
    next.top_bar_all_displays = d.top_bar_all_displays;
    next.top_bar_fullscreen = d.top_bar_fullscreen;
    next.icon_size = d.icon_size;
    next.icon_shape = d.icon_shape;
    next.dock_size = d.dock_size;
    next.dock_roundness = d.dock_roundness;
    next.icon_spacing = d.icon_spacing;
    next.magnification = d.magnification;
    next.magnification_radius = d.magnification_radius;
    next.smooth_dock_resize = d.smooth_dock_resize;
    next.smooth_app_focus = d.smooth_app_focus;
    next.dock_shadow = d.dock_shadow;
    next.dock_glass_blur = d.dock_glass_blur;
    next.glass_transparency = d.glass_transparency;
    next.drag_to_remove = d.drag_to_remove;
    next.drag_remove_distance = d.drag_remove_distance;
    next.resize_from_dock = d.resize_from_dock;
    next.recent_app_limit = d.recent_app_limit;
    next.folder_stack_fan = d.folder_stack_fan;
    next.animated_stacks = d.animated_stacks;
    next.reveal_sensitivity = d.reveal_sensitivity;
    next.foreground_only_hide = d.foreground_only_hide;
    next.cursor_display_only = d.cursor_display_only;
    next.quiet_fullscreen = d.quiet_fullscreen;
    next.recent_jump_lists = d.recent_jump_lists;
    next.desktop_reveal_action = d.desktop_reveal_action;
    next.focus_indicator = d.focus_indicator;
    next.dock_margin = d.dock_margin;
    next.glass_highlights = d.glass_highlights;
    next.glass_depth = d.glass_depth;
    next.system_accent_glass = d.system_accent_glass;
    next.dynamic_transparency = d.dynamic_transparency;
    next.tooltip_size = d.tooltip_size;
    next.tooltip_opacity = d.tooltip_opacity;
    next.animate_tooltips = d.animate_tooltips;
    next.elastic_magnification = d.elastic_magnification;
    next.animate_icon_entrance = d.animate_icon_entrance;
    next.animate_icon_exit = d.animate_icon_exit;
    next.smooth_icon_positions = d.smooth_icon_positions;
    next.animate_reveal = d.animate_reveal;
    next.scroll_switch_windows = d.scroll_switch_windows;
    next.context_window_actions = d.context_window_actions;
    next.middle_click_launch = d.middle_click_launch;
    next.shift_click_launch = d.shift_click_launch;
    next.temporary_pins_enabled = d.temporary_pins_enabled;
    next.undo_unpin = d.undo_unpin;
    next.show_frequent_apps = d.show_frequent_apps;
    next.file_drop_focus = d.file_drop_focus;
    next.launcher_settings_search = d.launcher_settings_search;
    next.launcher_windows_settings_search = d.launcher_windows_settings_search;
    next.launcher_recent_first = d.launcher_recent_first;
    next.focus_profile = d.focus_profile;
    next.task_view_action = d.task_view_action;
    next.frame_rate_limit = d.frame_rate_limit;
    next.adaptive_rendering = d.adaptive_rendering;
    next.adaptive_effects = d.adaptive_effects;
    next.indicator_motion = d.indicator_motion;
    next.badge_motion = d.badge_motion;
    next.magnification_curve = d.magnification_curve;
    next.icon_shadows = d.icon_shadows;
    next.directional_glass = d.directional_glass;
    next.smart_separators = d.smart_separators;
    next.minimized_window_limit = d.minimized_window_limit;
    next.minimized_window_tiles = d.minimized_window_tiles;
    next.stack_sort = d.stack_sort;
    next.stack_columns = d.stack_columns;
    next.stack_icons = d.stack_icons;
    next.stack_drop_copy = d.stack_drop_copy;
    next.downloads_stack = d.downloads_stack;
    next.restore_group_actions = d.restore_group_actions;
    next.workspace_menu = d.workspace_menu;
    next.window_placement_actions = d.window_placement_actions;
    next.startup_app_actions = d.startup_app_actions;
    next.launcher_group_sources = d.launcher_group_sources;
    next.remember_running_order = d.remember_running_order;
    next.remembered_running_order.clear();

    next.opacity = d.opacity;
    next.liquid_glass = d.liquid_glass;
    next.control_center_blur = d.control_center_blur;
    next.dock_style = d.dock_style;
    next.classic_reflections = d.classic_reflections;
    next.launch_bounce = d.launch_bounce;
    next.live_previews = d.live_previews;
    next.animations = d.animations;
    next.low_resource_mode = d.low_resource_mode;
    next.performance_profile = d.performance_profile;
    next.suspend_inactive_displays = d.suspend_inactive_displays;
    next.compact_rendering = d.compact_rendering;
    next.show_running = d.show_running;
    next.show_tooltips = d.show_tooltips;
    next.show_clock = d.show_clock;
    next.clock_24h = d.clock_24h;
    next.show_widgets = d.show_widgets;
    next.show_media = d.show_media;
    next.adaptive_glass = d.adaptive_glass;
    next.custom_tint = d.custom_tint;
    next.tint = d.tint;
    next.tint_control_center = d.tint_control_center;
    next.indicator_style = d.indicator_style;
    next.animation_speed = d.animation_speed;
    next.animation_profile = d.animation_profile;
    next.classic_settings_ui = d.classic_settings_ui;
    next.reduced_motion = d.reduced_motion;
    next.follow_windows_motion = d.follow_windows_motion;
    next.battery_saver_mode = d.battery_saver_mode;
    next.show_recent_apps = d.show_recent_apps;
    next.folder_stacks = d.folder_stacks;
    next.folder_stack_list = d.folder_stack_list;
    next.spring_loaded_folders = d.spring_loaded_folders;
    next.show_recycle_bin = d.show_recycle_bin;
    next.show_minimized_windows = d.show_minimized_windows;
    next.show_separators = d.show_separators;
    next.task_view_button = d.task_view_button;
    next.application_overview = d.application_overview;
    next.double_click_minimize = d.double_click_minimize;
    next.minimize_feedback = d.minimize_feedback;
    next.quick_calculator = d.quick_calculator;
    next.quick_commands = d.quick_commands;
    next.recent_documents = d.recent_documents;
    next.dock_display_count = d.dock_display_count;
    next.extra_displays = d.extra_displays;
    next.extra_display_profiles = d.extra_display_profiles;
    next.per_display_windows = d.per_display_windows;
    next.app_rules = d.app_rules;
    next.custom_indicator_color = d.custom_indicator_color;
    next.indicator_color = d.indicator_color;
    next.dedicated_tray = d.dedicated_tray;
    next.current_desktop_only = d.current_desktop_only;
    next.gaming_optimization = d.gaming_optimization;
    next.preview_delay_ms = d.preview_delay_ms;
    next.launcher_default_filter = d.launcher_default_filter;
    next.recent_document_limit = d.recent_document_limit;
    next.ensure_dock_fit();
}

/// A lightweight, local illustration rather than a desktop capture. Use the
/// draft values so it updates during slider drags, without creating windows.
pub(super) fn dock_appearance_preview(ui: &mut Ui, p: Palette, settings: &Settings) {
    ui.label(RichText::new("Live dock preview").strong().color(p.text));
    let light = match settings.theme {
        Theme::Light => true,
        Theme::Dark => false,
        Theme::System => quick_light(p),
    };
    let palette = Palette::new(light);
    let vertical = settings.dock_edge.vertical();
    let (scene, _) = ui.allocate_exact_size(
        vec2(
            ui.available_width().max(1.0),
            if vertical { 220.0 } else { 138.0 },
        ),
        Sense::hover(),
    );
    let painter = ui.painter().with_clip_rect(scene);
    let backdrop = if light {
        Color32::from_rgb(211, 226, 244)
    } else {
        Color32::from_rgb(30, 49, 73)
    };
    painter.rect_filled(scene, 12.0, backdrop);
    // Abstract desktop colors behind the translucent dock, not captured wallpaper.
    painter.circle_filled(
        scene.left_top() + vec2(scene.width() * 0.23, 18.0),
        70.0,
        if light {
            Color32::from_rgb(182, 208, 238)
        } else {
            Color32::from_rgb(47, 77, 109)
        },
    );
    let along = if vertical {
        scene.height()
    } else {
        scene.width()
    };
    let across = if vertical {
        scene.width()
    } else {
        scene.height()
    };
    let size = settings.icon_size.max(1.0);
    let magnified = size * settings.magnification;
    let length = size * 2.0 + magnified + settings.icon_spacing * 2.0 + 18.0;
    let thickness = settings.dock_size.max(size + 12.0);
    let envelope = thickness + (magnified - size).max(0.0);
    let scale = ((along - 16.0) / length)
        .min((across - 16.0) / envelope)
        .min(1.0)
        .max(0.01);
    let (length, thickness) = (length * scale, thickness * scale);
    let dock_size = if vertical {
        vec2(thickness, length)
    } else {
        vec2(length, thickness)
    };
    let center = match settings.dock_edge {
        DockEdge::Top => pos2(scene.center().x, scene.top() + thickness / 2.0 + 8.0),
        DockEdge::Bottom => pos2(scene.center().x, scene.bottom() - thickness / 2.0 - 8.0),
        DockEdge::Left => pos2(scene.left() + thickness / 2.0 + 8.0, scene.center().y),
        DockEdge::Right => pos2(scene.right() - thickness / 2.0 - 8.0, scene.center().y),
    };
    let dock = Rect::from_center_size(center, dock_size);
    let radius = crate::geometry::dock_corner_radius(dock, settings.effective_roundness());
    let base = if settings.custom_tint {
        Color32::from_rgb(settings.tint[0], settings.tint[1], settings.tint[2])
    } else if settings.dock_style == DockStyle::Retro {
        if light {
            Color32::from_rgb(210, 214, 220)
        } else {
            Color32::from_rgb(53, 58, 65)
        }
    } else if settings.effective_glass() {
        let [r, g, b] = crate::dock_features::glass_base(light);
        Color32::from_rgb(r, g, b)
    } else {
        palette.panel
    };
    let alpha = if settings.effective_glass() {
        crate::dock_features::glass_alpha(
            settings.opacity,
            settings.glass_transparency,
            settings.dock_glass_blur && !settings.low_resource_mode,
        )
    } else {
        f32::from(settings.opacity) * 2.55
    }
    .round() as u8;
    painter.rect_filled(dock, radius, base.gamma_multiply(f32::from(alpha) / 255.0));
    if !settings.effective_glass() {
        painter.rect_stroke(dock, radius, Stroke::new(1.0_f32, palette.border));
    }
    if settings.effective_glass() {
        glass_surface(
            &painter,
            dock,
            radius,
            light,
            settings.glass_highlights,
            settings.glass_depth,
            vertical,
        );
    }
    let gap = settings.icon_spacing * scale;
    let mut cursor = -length / 2.0 + 9.0 * scale;
    for (i, icon) in [Icon::Sliders, Icon::Gear, Icon::Sun]
        .into_iter()
        .enumerate()
    {
        let side = if i == 1 {
            magnified * scale
        } else {
            size * scale
        };
        let at = cursor + side / 2.0;
        let zoom_offset = (side - size * scale).max(0.0) / 2.0;
        let inward = match settings.dock_edge {
            DockEdge::Top => vec2(0.0, zoom_offset),
            DockEdge::Bottom => vec2(0.0, -zoom_offset),
            DockEdge::Left => vec2(zoom_offset, 0.0),
            DockEdge::Right => vec2(-zoom_offset, 0.0),
        };
        let c = center
            + if vertical {
                vec2(0.0, at)
            } else {
                vec2(at, 0.0)
            }
            + inward;
        let tile = Rect::from_center_size(c, vec2(side, side));
        if i == 1 {
            let artwork = icon_tile(&painter, tile, settings.icon_shape, light, 1.0);
            settings_app_icon(&painter, artwork, light, IconShape::Native);
        } else {
            let fill = if i == 0 {
                Color32::from_rgb(56, 117, 194)
            } else {
                Color32::from_rgb(38, 139, 122)
            };
            painter.rect_filled(tile, settings.icon_shape.radius(side), fill);
            if side >= 23.0 {
                glyph(&painter, c, icon, Color32::WHITE);
            }
        }
        cursor += side + gap;
        if i == 1 && settings.indicator_style != crate::settings::IndicatorStyle::None {
            let dot = match settings.dock_edge {
                DockEdge::Top => pos2(c.x, dock.top() + 3.0),
                DockEdge::Bottom => pos2(c.x, dock.bottom() - 3.0),
                DockEdge::Left => pos2(dock.left() + 3.0, c.y),
                DockEdge::Right => pos2(dock.right() - 3.0, c.y),
            };
            use crate::settings::IndicatorStyle;
            let indicator = if settings.custom_indicator_color {
                let [r, g, b] = settings.indicator_color;
                Color32::from_rgb(r, g, b)
            } else {
                palette.accent
            };
            match settings.indicator_style {
                IndicatorStyle::Bars => {
                    let size = if vertical {
                        vec2(3.0, 12.0)
                    } else {
                        vec2(12.0, 3.0)
                    };
                    painter.rect_filled(Rect::from_center_size(dot, size), 1.5, indicator);
                }
                IndicatorStyle::Glow => {
                    painter.circle_filled(dot, 6.0, indicator.gamma_multiply(0.3));
                    painter.circle_filled(dot, 2.5, indicator);
                }
                _ => {
                    painter.circle_filled(dot, 2.0, indicator);
                }
            }
        }
    }
    msg(
        ui,
        p,
        "Illustrative preview · desktop blur and running apps may differ.",
    );
}

pub(super) fn appearance_tab(
    ui: &mut Ui,
    p: Palette,
    next: &mut Settings,
    monitors: usize,
    out: &mut Vec<Command>,
) {
    let page = section_navigation(
        ui,
        p,
        SettingsTab::Appearance,
        catalog::DESKTOP,
        settings_motion_enabled(next),
    );
    match page {
        DesktopPage::Home => {}
        DesktopPage::Topbar => topbar_preferences(ui, p, next),
        DesktopPage::Personalization => {
            settings_card(ui, p, "Appearance", |ui| {
                setting_heading(
                    ui,
                    p,
                    &mut next.theme,
                    factory_settings().theme,
                    "Color theme",
                );
                ui.horizontal_wrapped(|ui| {
                    settings_chip_value(ui, p, &mut next.theme, Theme::System, "System");
                    settings_chip_value(ui, p, &mut next.theme, Theme::Light, "Light");
                    settings_chip_value(ui, p, &mut next.theme, Theme::Dark, "Dark");
                });
                ui.spacing_mut().slider_width = (ui.available_width() - 85.0).clamp(72.0, 300.0);
                setting_heading(
                    ui,
                    p,
                    &mut next.dock_style,
                    factory_settings().dock_style,
                    "Dock style",
                );
                ui.horizontal_wrapped(|ui| {
                    settings_chip_value(
                        ui,
                        p,
                        &mut next.dock_style,
                        DockStyle::Classic,
                        "Classic shelf",
                    );
                    settings_chip_value(ui, p, &mut next.dock_style, DockStyle::Modern, "Modern");
                    settings_chip_value(ui, p, &mut next.dock_style, DockStyle::Retro, "Retro");
                    settings_chip_value(ui, p, &mut next.dock_style, DockStyle::Glass, "Glass");
                });
                let modern = next.dock_style == DockStyle::Modern;
                setting_heading(
                    ui,
                    p,
                    &mut next.opacity,
                    factory_settings().opacity,
                    "Dock opacity",
                );
                ui.add(Slider::new(&mut next.opacity, crate::settings::OPACITY).suffix("%"));
                setting_heading(
                    ui,
                    p,
                    &mut next.dock_shadow,
                    factory_settings().dock_shadow,
                    "Dock shadow",
                );
                ui.add(
                    Slider::new(&mut next.dock_shadow, crate::settings::EFFECT_PERCENT).suffix("%"),
                );
                resettable_detail_switch(
                    ui,
                    p,
                    &mut next.dock_glass_blur,
                    factory_settings().dock_glass_blur,
                    "Native frosted glass",
                    "Use Windows desktop acrylic when available in the Glass style.",
                    Some(Icon::Sun),
                );
                ui.add_enabled_ui(next.dock_glass_blur, |ui| {
                    setting_heading(
                        ui,
                        p,
                        &mut next.glass_transparency,
                        factory_settings().glass_transparency,
                        "Glass transparency",
                    );
                    ui.add(
                        Slider::new(
                            &mut next.glass_transparency,
                            crate::settings::EFFECT_PERCENT,
                        )
                        .suffix("%"),
                    );
                });
                CollapsingHeader::new("Advanced appearance").show(ui, |ui| {
                    setting_heading(
                        ui,
                        p,
                        &mut next.classic_settings_ui,
                        factory_settings().classic_settings_ui,
                        "Settings layout",
                    );
                    ui.horizontal_wrapped(|ui| {
                        settings_chip_value(ui, p, &mut next.classic_settings_ui, false, "Modern");
                        settings_chip_value(ui, p, &mut next.classic_settings_ui, true, "Classic");
                    });
                    ui.add_enabled_ui(modern, |ui| {
                        resettable_switch(
                            ui,
                            p,
                            &mut next.liquid_glass,
                            factory_settings().liquid_glass,
                            "Frosted glass background",
                        );
                    });
                    ui.add_enabled_ui(!next.dock_edge.vertical(), |ui| {
                        resettable_switch(
                            ui,
                            p,
                            &mut next.classic_reflections,
                            factory_settings().classic_reflections,
                            "Icon reflections (horizontal dock)",
                        );
                    });
                    setting_heading(
                        ui,
                        p,
                        &mut next.dock_roundness,
                        factory_settings().dock_roundness,
                        "Corner roundness",
                    );
                    ui.add_enabled(
                        modern,
                        Slider::new(&mut next.dock_roundness, crate::settings::DOCK_ROUNDNESS)
                            .suffix("%"),
                    );
                });
            });
            settings_card(ui, p, "Custom color tint", |ui| {
                resettable_detail_switch(
                    ui,
                    p,
                    &mut next.custom_tint,
                    factory_settings().custom_tint,
                    "Custom dock tint",
                    "Off uses the neutral glass of the current theme.",
                    None,
                );
                ui.add_enabled_ui(next.custom_tint, |ui| {
                    setting_heading(ui, p, &mut next.tint, factory_settings().tint, "Tint color");
                    ui.color_edit_button_srgb(&mut next.tint);
                    resettable_switch(
                        ui,
                        p,
                        &mut next.tint_control_center,
                        factory_settings().tint_control_center,
                        "Also tint the Control Center and other windows",
                    );
                });
            });
            settings_card(ui, p, "Glass material", |ui| {
                ui.add_enabled_ui(next.effective_glass(), |ui| {
                    setting_heading(ui, p, &mut next.glass_highlights, factory_settings().glass_highlights, "Edge highlights");
                    ui.add(Slider::new(&mut next.glass_highlights, crate::settings::EFFECT_PERCENT).suffix("%"));
                    setting_heading(ui, p, &mut next.glass_depth, factory_settings().glass_depth, "Optical depth");
                    ui.add(Slider::new(&mut next.glass_depth, crate::settings::EFFECT_PERCENT).suffix("%"));
                    resettable_detail_switch(ui, p, &mut next.system_accent_glass, false, "Follow Windows accent", "Uses the system glass color, including wallpaper-based accent when Windows is configured that way.", None);
                    resettable_switch(ui, p, &mut next.dynamic_transparency, true, "Adjust transparency behind windows");
                    resettable_switch(ui, p, &mut next.directional_glass, false, "Cursor-responsive glass highlights");
                });
            });
            settings_card(ui, p, "Appearance presets", |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Clear glass").clicked() {
                        next.dock_style = DockStyle::Glass;
                        next.liquid_glass = true;
                        next.dock_glass_blur = true;
                        next.glass_transparency = 82;
                        next.glass_highlights = 80;
                        next.glass_depth = 58;
                        next.custom_tint = false;
                    }
                    if ui.button("Soft glass").clicked() {
                        next.dock_style = DockStyle::Modern;
                        next.liquid_glass = true;
                        next.dock_glass_blur = true;
                        next.glass_transparency = 45;
                        next.glass_highlights = 58;
                        next.glass_depth = 78;
                    }
                    if ui.button("Solid").clicked() {
                        next.dock_style = DockStyle::Modern;
                        next.liquid_glass = false;
                        next.opacity = 100;
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Save current appearance").clicked() {
                        next.saved_appearance =
                            Some(crate::settings::AppearancePreset::capture(next));
                    }
                    if ui
                        .add_enabled(
                            next.saved_appearance.is_some(),
                            Button::new("Restore saved appearance"),
                        )
                        .clicked()
                    {
                        if let Some(saved) = next.saved_appearance.clone() {
                            saved.apply(next);
                        }
                    }
                    if ui
                        .add_enabled(next.saved_appearance.is_some(), Button::new("Forget saved"))
                        .clicked()
                    {
                        next.saved_appearance = None;
                    }
                });
            });
            settings_card(ui, p, "", |ui| dock_appearance_preview(ui, p, next));
            settings_card(ui, p, "Dock separators", |ui| {
                separator_preferences(ui, p, next)
            });
        }
        DesktopPage::DockIcons => {
            settings_card(ui, p, "Icon shape and proportions", |ui| {
                ui.spacing_mut().slider_width = (ui.available_width() - 85.0).clamp(72.0, 300.0);
                setting_heading(
                    ui,
                    p,
                    &mut next.icon_shape,
                    factory_settings().icon_shape,
                    "Icon shape",
                );
                ui.horizontal_wrapped(|ui| {
                    for shape in IconShape::ALL {
                        settings_chip_value(ui, p, &mut next.icon_shape, shape, shape.label());
                    }
                });
                ui.separator();
                setting_heading(
                    ui,
                    p,
                    &mut next.icon_size,
                    factory_settings().icon_size,
                    "Icon size",
                );
                ui.add(
                    Slider::new(&mut next.icon_size, crate::settings::ICON_SIZE)
                        .integer()
                        .suffix(" px"),
                );
                next.ensure_dock_fit();
                let minimum_height = next.minimum_dock_height();
                setting_heading(
                    ui,
                    p,
                    &mut next.dock_size,
                    factory_settings().dock_size.max(minimum_height),
                    "Dock height",
                );
                ui.add(
                    Slider::new(&mut next.dock_size, minimum_height..=99.0)
                        .integer()
                        .suffix(" px"),
                );
                msg(ui, p, "The dock stays tall enough to fit its icons.");
                if ui.button("Fit dock to icons").clicked() {
                    next.dock_size = 40.0_f32.max(minimum_height);
                }
                setting_heading(
                    ui,
                    p,
                    &mut next.icon_spacing,
                    factory_settings().icon_spacing,
                    "Icon spacing",
                );
                ui.add(
                    Slider::new(&mut next.icon_spacing, crate::settings::ICON_SPACING)
                        .integer()
                        .suffix(" px"),
                );
                setting_heading(
                    ui,
                    p,
                    &mut next.magnification,
                    factory_settings().magnification,
                    "Hover magnification",
                );
                ui.add(
                    Slider::new(&mut next.magnification, crate::settings::MAGNIFICATION)
                        .step_by(0.05)
                        .max_decimals(2)
                        .suffix("×"),
                );
            });
            settings_card(ui, p, "Icon behavior", |ui| {
                setting_heading(
                    ui,
                    p,
                    &mut next.magnification_radius,
                    factory_settings().magnification_radius,
                    "Magnification radius",
                );
                ui.add(
                    Slider::new(
                        &mut next.magnification_radius,
                        crate::settings::MAGNIFICATION_RADIUS,
                    )
                    .step_by(0.1)
                    .suffix(" icons"),
                );
                resettable_switch(
                    ui,
                    p,
                    &mut next.focus_indicator,
                    factory_settings().focus_indicator,
                    "Highlight focused application",
                );
                resettable_detail_switch(ui, p, &mut next.resize_from_dock, factory_settings().resize_from_dock,
                    "Resize directly from dock", "Drag the divider beside the status controls to resize icons and dock thickness.", Some(Icon::Sliders));
                resettable_detail_switch(ui, p, &mut next.drag_to_remove, factory_settings().drag_to_remove,
                    "Drag to unpin", "Drag a pinned app away from the dock to remove its shortcut. The app is not uninstalled.", None);
                ui.add_enabled_ui(next.drag_to_remove, |ui| {
                    setting_heading(
                        ui,
                        p,
                        &mut next.drag_remove_distance,
                        factory_settings().drag_remove_distance,
                        "Unpin distance",
                    );
                    ui.add(
                        Slider::new(
                            &mut next.drag_remove_distance,
                            crate::settings::DRAG_REMOVE_DISTANCE,
                        )
                        .step_by(0.1)
                        .suffix(" icons"),
                    );
                });
            });
            settings_card(ui, p, "Indicators", |ui| {
                setting_heading(
                    ui,
                    p,
                    &mut next.indicator_style,
                    factory_settings().indicator_style,
                    "Running indicator",
                );
                ui.horizontal_wrapped(|ui| {
                    use crate::settings::IndicatorStyle::*;
                    for (style, label) in [
                        (Automatic, "Auto"),
                        (Dots, "Dots"),
                        (Bars, "Bars"),
                        (Glow, "Glow"),
                        (None, "None"),
                    ] {
                        settings_chip_value(ui, p, &mut next.indicator_style, style, label);
                    }
                });
                resettable_switch(
                    ui,
                    p,
                    &mut next.custom_indicator_color,
                    factory_settings().custom_indicator_color,
                    "Custom running indicator color",
                );
                ui.add_enabled_ui(next.custom_indicator_color, |ui| {
                    setting_heading(
                        ui,
                        p,
                        &mut next.indicator_color,
                        factory_settings().indicator_color,
                        "Indicator color",
                    );
                    ui.color_edit_button_srgb(&mut next.indicator_color);
                });
            });
            settings_card(ui, p, "Icon labels and gestures", |ui| {
                setting_heading(
                    ui,
                    p,
                    &mut next.tooltip_size,
                    factory_settings().tooltip_size,
                    "Tooltip text size",
                );
                ui.add(
                    Slider::new(&mut next.tooltip_size, crate::settings::TOOLTIP_SIZE)
                        .suffix(" pt"),
                );
                setting_heading(
                    ui,
                    p,
                    &mut next.tooltip_opacity,
                    factory_settings().tooltip_opacity,
                    "Tooltip opacity",
                );
                ui.add(
                    Slider::new(&mut next.tooltip_opacity, crate::settings::OPACITY).suffix("%"),
                );
                resettable_switch(
                    ui,
                    p,
                    &mut next.middle_click_launch,
                    true,
                    "Middle-click opens another instance",
                );
                resettable_switch(
                    ui,
                    p,
                    &mut next.shift_click_launch,
                    true,
                    "Shift-click opens another instance",
                );
                resettable_switch(
                    ui,
                    p,
                    &mut next.scroll_switch_windows,
                    false,
                    "Scroll over app to cycle windows",
                );
                resettable_switch(
                    ui,
                    p,
                    &mut next.context_window_actions,
                    true,
                    "Minimize application and other windows from app menu",
                );
            });
            settings_card(ui, p, "Icon appearance", |ui| {
                resettable_switch(ui, p, &mut next.icon_shadows, false, "Soft icon shadows");
                setting_heading(
                    ui,
                    p,
                    &mut next.magnification_curve,
                    0,
                    "Magnification falloff",
                );
                ui.horizontal_wrapped(|ui| {
                    for (id, label) in [(0, "Natural"), (1, "Soft"), (2, "Focused")] {
                        settings_chip_value(ui, p, &mut next.magnification_curve, id, label);
                    }
                });
            });
            settings_card(ui, p, "Custom app icons", |ui| app_rules(ui, p, next, true));
            settings_card(ui, p, "", |ui| dock_appearance_preview(ui, p, next));
        }
        DesktopPage::Motion => {
            settings_card(ui, p, "Display-aware rendering", |ui| {
                let ceiling = display_frame_ceiling(&display_info(ui.ctx()), next);
                msg(ui, p, &format!("Active dock refresh ceiling: {ceiling} FPS. Uses the slowest active dock display; unknown rates use a conservative 30 FPS."));
                resettable_detail_switch(ui, p, &mut next.adaptive_rendering, true, "Adaptive refresh rate", "Render at the active rate during interaction, and reduce scheduled repaint work when idle.", None);
                let mut automatic = next.frame_rate_limit == 0;
                if ui
                    .checkbox(&mut automatic, "Match display refresh rate")
                    .changed()
                {
                    next.frame_rate_limit = if automatic { 0 } else { ceiling };
                }
                if !automatic {
                    let mut cap = next.frame_rate_limit.min(ceiling).max(1);
                    if ui
                        .add(Slider::new(&mut cap, 1..=ceiling).suffix(" FPS"))
                        .changed()
                    {
                        next.frame_rate_limit = cap;
                    }
                }
                resettable_switch(
                    ui,
                    p,
                    &mut next.adaptive_effects,
                    true,
                    "Limit effects to 30 FPS on battery saver or low-resource mode",
                );
            });
            settings_card(ui, p, "Motion details", |ui| {
                ui.add_enabled_ui(settings_motion_enabled(next), |ui| {
                    resettable_switch(
                        ui,
                        p,
                        &mut next.elastic_magnification,
                        true,
                        "Elastic hover magnification",
                    );
                    resettable_switch(
                        ui,
                        p,
                        &mut next.animate_icon_entrance,
                        true,
                        "Animate new icons",
                    );
                    resettable_switch(
                        ui,
                        p,
                        &mut next.animate_icon_exit,
                        true,
                        "Animate departing icons",
                    );
                    resettable_switch(
                        ui,
                        p,
                        &mut next.smooth_icon_positions,
                        true,
                        "Smooth reordering and overflow scrolling",
                    );
                    resettable_switch(ui, p, &mut next.animate_reveal, true, "Animate dock reveal");
                    resettable_switch(ui, p, &mut next.animate_tooltips, true, "Fade icon labels");
                    resettable_switch(
                        ui,
                        p,
                        &mut next.indicator_motion,
                        true,
                        "Fade running indicators",
                    );
                    resettable_switch(
                        ui,
                        p,
                        &mut next.badge_motion,
                        true,
                        "Animate new notification badges",
                    );
                });
                setting_heading(ui, p, &mut next.focus_profile, 0, "Focus profile");
                ui.horizontal_wrapped(|ui| {
                    for (id, label) in [
                        (0, "Normal"),
                        (1, "Focus"),
                        (2, "Presentation"),
                        (3, "Gaming"),
                    ] {
                        settings_chip_value(ui, p, &mut next.focus_profile, id, label);
                    }
                });
                msg(ui, p, "Focus and Presentation silence dock alerts. Presentation also hides the dock during fullscreen; Gaming reduces dock motion and resource use.");
            });

            settings_card(ui, p, "Performance and animation", |ui| {
                ui.label("Performance profile");
                ComboBox::from_id_salt("performance-profile")
                    .selected_text(next.performance_profile.label())
                    .show_ui(ui, |ui| {
                        for profile in crate::performance::Profile::ALL {
                            ui.selectable_value(
                                &mut next.performance_profile,
                                profile,
                                profile.label(),
                            );
                        }
                    });
                resettable_detail_switch(ui, p, &mut next.suspend_inactive_displays, true,
                    "Suspend inactive displays", "After five minutes, release secondary dock and TopBar rendering resources. Wake when activity is observed; primary navigation remains available.", Some(Icon::Power));

                resettable_detail_switch(
                    ui, p, &mut next.low_resource_mode, factory_settings().low_resource_mode,
                    "Low-resource mode",
                    "Pause decorative motion, live previews and native acrylic; poll background services less often. Taskbar protection stays enabled.",
                    Some(Icon::Power),
                );
                ui.separator();
                let current = if !next.animations {
                    0u8
                } else if next.reduced_motion {
                    1
                } else {
                    2
                };
                let mut choice = current;
                let defaults = factory_settings();
                let default_choice = if !defaults.animations {
                    0
                } else if defaults.reduced_motion {
                    1
                } else {
                    2
                };
                setting_heading(ui, p, &mut choice, default_choice, "Animation level");
                ui.horizontal_wrapped(|ui| {
                    settings_chip_value(ui, p, &mut choice, 0, "Off");
                    settings_chip_value(ui, p, &mut choice, 1, "Reduced");
                    settings_chip_value(ui, p, &mut choice, 2, "Full");
                });
                if choice != current {
                    next.animations = choice != 0;
                    next.reduced_motion = choice == 1;
                }
                ui.add_enabled_ui(
                    next.animations && !next.reduced_motion && !next.low_resource_mode,
                    |ui| {
                        use crate::settings::AnimationProfile::*;
                        setting_heading(
                            ui,
                            p,
                            &mut next.animation_profile,
                            factory_settings().animation_profile,
                            "Motion profile",
                        );
                        ui.horizontal_wrapped(|ui| {
                            for (profile, name) in [
                                (Fast, "Fast"),
                                (Smooth, "Smooth"),
                                (Playful, "Playful"),
                                (Minimal, "Minimal"),
                            ] {
                                settings_chip_value(
                                    ui,
                                    p,
                                    &mut next.animation_profile,
                                    profile,
                                    name,
                                );
                            }
                        });
                    },
                );
                resettable_switch(
                    ui,
                    p,
                    &mut next.live_previews,
                    factory_settings().live_previews,
                    "Live window previews",
                );
                ui.separator();
                resettable_detail_switch(
                    ui,
                    p,
                    &mut next.gaming_optimization,
                    factory_settings().gaming_optimization,
                    "Gaming optimization",
                    "Reduce animation and preview work while a fullscreen application is active.",
                    Some(Icon::Power),
                );
                setting_heading(
                    ui,
                    p,
                    &mut next.preview_delay_ms,
                    factory_settings().preview_delay_ms,
                    "Window preview hover delay",
                );
                ui.add(
                    Slider::new(
                        &mut next.preview_delay_ms,
                        crate::settings::PREVIEW_DELAY_MS,
                    )
                    .suffix(" ms"),
                );
                resettable_switch(
                    ui,
                    p,
                    &mut next.quiet_fullscreen,
                    factory_settings().quiet_fullscreen,
                    "Quiet notifications during fullscreen",
                );
                ui.add_enabled_ui(settings_motion_enabled(next), |ui| {
                    resettable_switch(
                        ui,
                        p,
                        &mut next.smooth_dock_resize,
                        factory_settings().smooth_dock_resize,
                        "Animate dock expansion and contraction",
                    );
                    resettable_switch(
                        ui,
                        p,
                        &mut next.smooth_app_focus,
                        factory_settings().smooth_app_focus,
                        "Animate application focus changes",
                    );
                    resettable_switch(
                        ui,
                        p,
                        &mut next.animated_stacks,
                        factory_settings().animated_stacks,
                        "Animate folder stacks",
                    );
                });
                CollapsingHeader::new("Advanced performance").show(ui, |ui| {
                    resettable_switch(
                        ui,
                        p,
                        &mut next.battery_saver_mode,
                        factory_settings().battery_saver_mode,
                        "Reduce motion in Windows battery saver",
                    );
                    ui.add_enabled_ui(settings_motion_enabled(next), |ui| {
                        setting_heading(
                            ui,
                            p,
                            &mut next.animation_speed,
                            factory_settings().animation_speed,
                            "Animation speed",
                        );
                        ui.add(Slider::new(&mut next.animation_speed, 0.5..=2.0).suffix("×"));
                        resettable_switch(
                            ui,
                            p,
                            &mut next.launch_bounce,
                            factory_settings().launch_bounce,
                            "Launch bounce",
                        );
                        resettable_switch(
                            ui,
                            p,
                            &mut next.minimize_feedback,
                            factory_settings().minimize_feedback,
                            "Animate window toward dock icon",
                        );
                    });
                    resettable_switch(
                        ui,
                        p,
                        &mut next.compact_rendering,
                        factory_settings().compact_rendering,
                        "Compact rendering",
                    )
                    .on_hover_text("Reduces GPU work by rendering only the dock and open panel.");
                });
            });
        }
        DesktopPage::Contents => {
            settings_card(ui, p, "Window and workspace actions", |ui| {
                resettable_switch(
                    ui,
                    p,
                    &mut next.restore_group_actions,
                    true,
                    "Restore and minimize app windows together",
                );
                resettable_detail_switch(ui,p,&mut next.window_placement_actions,true,"Window placement actions",
                    "Right-click a running app to tile, move, remember or restore its front window. Automatic restoration is separately controlled per app.",None);
                resettable_switch(
                    ui,
                    p,
                    &mut next.workspace_menu,
                    true,
                    "Previous and next virtual desktop in dock menus",
                );
                resettable_detail_switch(ui,p,&mut next.startup_app_actions,false,"Per-app sign-in shortcuts",
                    "Add or remove a DesktopUI-owned Startup shortcut from an app's right-click menu. Turning this menu off does not delete existing shortcuts; remove them first if desired.",None);
                resettable_detail_switch(ui,p,&mut next.remember_running_order,false,"Remember running application order",
                    "Stores app identities and their order locally so returning apps keep a stable position.",None);
                if ui.button("Forget saved running order").clicked() {
                    next.remembered_running_order.clear();
                }

                ui.add_enabled_ui(next.show_minimized_windows, |ui| {
                    setting_heading(
                        ui,
                        p,
                        &mut next.minimized_window_limit,
                        8,
                        "Minimized window limit",
                    );
                    ui.add(Slider::new(&mut next.minimized_window_limit, 1..=16));
                    resettable_switch(
                        ui,
                        p,
                        &mut next.minimized_window_tiles,
                        true,
                        "Minimized window tiles",
                    );
                });
            });
            settings_card(ui, p, "Folder stacks", |ui| {
                resettable_switch(
                    ui,
                    p,
                    &mut next.downloads_stack,
                    false,
                    "Show Downloads stack",
                );
                setting_heading(ui, p, &mut next.stack_sort, 0, "Sort folders by");
                ui.horizontal_wrapped(|ui| {
                    for (id, label) in [
                        (0, "Name"),
                        (1, "Modified"),
                        (2, "Created"),
                        (3, "File type"),
                    ] {
                        settings_chip_value(ui, p, &mut next.stack_sort, id, label);
                    }
                });
                setting_heading(ui, p, &mut next.stack_columns, 3, "Grid columns");
                ui.add(Slider::new(&mut next.stack_columns, 2..=5));
                resettable_switch(ui, p, &mut next.stack_icons, true, "Show file-type icons");
                resettable_detail_switch(ui,p,&mut next.stack_drop_copy,false,"Copy dropped files to folder stacks",
                    "Copies regular local files up to 512 MB. Originals are retained and existing files are never overwritten.",None);
            });
            settings_card(ui, p, "Pinning and application behavior", |ui| {
                if ui
                    .button("Import pinned apps from Windows taskbar")
                    .clicked()
                {
                    out.push(Command::ImportTaskbarPins);
                }
                msg(ui, p, "Adds your taskbar's pinned apps to the dock. Your taskbar and current dock apps stay as they are.");
                ui.separator();
                resettable_switch(
                    ui,
                    p,
                    &mut next.temporary_pins_enabled,
                    true,
                    "Temporary pins (until DesktopUI exits)",
                );
                resettable_switch(
                    ui,
                    p,
                    &mut next.undo_unpin,
                    true,
                    "Undo last unpin from dock menu",
                );
                resettable_detail_switch(ui, p, &mut next.show_frequent_apps, false, "Frequently used applications", "Ranks applications by foreground visits in this session only. No usage data is saved or sent.", None);
                resettable_switch(
                    ui,
                    p,
                    &mut next.file_drop_focus,
                    false,
                    "Bring compatible app forward when hovering a dropped file",
                );
                ui.label("Desktop shortcut action");
                ui.horizontal_wrapped(|ui| {
                    settings_chip_value(ui, p, &mut next.task_view_action, 0, "Window overview");
                    settings_chip_value(ui, p, &mut next.task_view_action, 1, "Show desktop");
                });
                if settings_nav_row(ui, p, "Back up or restore dock layout", NavIcon::Refresh) {
                    open_settings_link(ui.ctx(), SettingsTab::System, GeneralPage::Startup);
                }
            });

            settings_card(ui, p, "Applications and dock items", |ui| {
                resettable_switch(
                    ui,
                    p,
                    &mut next.show_running,
                    factory_settings().show_running,
                    "Show unpinned running apps",
                );
                resettable_switch(
                    ui,
                    p,
                    &mut next.show_recent_apps,
                    factory_settings().show_recent_apps,
                    "Recent applications",
                );
                ui.add_enabled_ui(next.show_recent_apps, |ui| {
                    setting_heading(
                        ui,
                        p,
                        &mut next.recent_app_limit,
                        factory_settings().recent_app_limit,
                        "Recent application limit",
                    );
                    ui.add(Slider::new(
                        &mut next.recent_app_limit,
                        crate::settings::RECENT_LIMIT,
                    ));
                });
                resettable_detail_switch(ui, p, &mut next.recent_jump_lists, factory_settings().recent_jump_lists,
                    "Application recent destinations", "Read supported Windows Jump List recent documents on demand; custom tasks and pinned items are not exposed.", Some(Icon::Window));
                resettable_switch(
                    ui,
                    p,
                    &mut next.desktop_reveal_action,
                    factory_settings().desktop_reveal_action,
                    "Show desktop in dock menu",
                );
                resettable_switch(
                    ui,
                    p,
                    &mut next.folder_stacks,
                    factory_settings().folder_stacks,
                    "Pinned folder stacks",
                );
                ui.add_enabled_ui(next.folder_stacks || next.downloads_stack, |ui| {
                    let mut layout = if next.folder_stack_list {
                        1u8
                    } else if next.folder_stack_fan {
                        2
                    } else {
                        0
                    };
                    setting_heading(ui, p, &mut layout, 0, "Folder stack layout");
                    ui.horizontal_wrapped(|ui| {
                        settings_chip_value(ui, p, &mut layout, 0, "Grid");
                        settings_chip_value(ui, p, &mut layout, 1, "List");
                        settings_chip_value(ui, p, &mut layout, 2, "Fan");
                    });
                    next.folder_stack_list = layout == 1;
                    next.folder_stack_fan = layout == 2;
                    resettable_switch(
                        ui,
                        p,
                        &mut next.spring_loaded_folders,
                        factory_settings().spring_loaded_folders,
                        "Open a folder when dragging files over its icon",
                    );
                });
                resettable_switch(
                    ui,
                    p,
                    &mut next.show_recycle_bin,
                    factory_settings().show_recycle_bin,
                    "Recycle Bin",
                );
                resettable_switch(
                    ui,
                    p,
                    &mut next.show_minimized_windows,
                    factory_settings().show_minimized_windows,
                    "Separate minimized windows",
                );
                resettable_switch(
                    ui,
                    p,
                    &mut next.task_view_button,
                    factory_settings().task_view_button,
                    "Windows Task View shortcut",
                );
                resettable_switch(
                    ui,
                    p,
                    &mut next.application_overview,
                    factory_settings().application_overview,
                    "Show window picker for apps with multiple windows",
                );
                resettable_switch(
                    ui,
                    p,
                    &mut next.double_click_minimize,
                    factory_settings().double_click_minimize,
                    "Double-click to minimize all app windows",
                );
            });
            settings_card(ui, p, "Application rules", |ui| {
                app_rules(ui, p, next, false)
            });
            settings_card(ui, p, "Virtual desktops and tray", |ui| {
                resettable_detail_switch(ui, p, &mut next.current_desktop_only, factory_settings().current_desktop_only,
                    "Only windows on the current virtual desktop", "Pinned apps stay available. Windows on other desktops are hidden when Windows reports their desktop.", Some(Icon::Sliders));
                resettable_detail_switch(ui, p, &mut next.dedicated_tray, factory_settings().dedicated_tray,
                    "Dedicated system tray", "Show system status, quick controls and your chosen app shortcuts in a separate panel.", Some(Icon::Sliders));
            });
            settings_card(ui, p, "Indicators & status", |ui| {
                resettable_switch(
                    ui,
                    p,
                    &mut next.show_tooltips,
                    factory_settings().show_tooltips,
                    "App name tooltips",
                );
                if !next.top_bar_enabled {
                    resettable_switch(
                        ui,
                        p,
                        &mut next.show_clock,
                        factory_settings().show_clock,
                        "Show clock",
                    );
                }
                resettable_switch(
                    ui,
                    p,
                    &mut next.show_media,
                    factory_settings().show_media,
                    "Show media player",
                );
                msg(
                    ui,
                    p,
                    "Right-click the dock player to move it to TopBar. Click its track title to move it back. When the player is off, playback controls remain in Control Center.",
                );
                if !next.top_bar_enabled {
                    ui.add_enabled_ui(next.show_clock, |ui| {
                        setting_heading(
                            ui,
                            p,
                            &mut next.clock_24h,
                            factory_settings().clock_24h,
                            "Time format",
                        );
                        ui.horizontal_wrapped(|ui| {
                            ui.selectable_value(&mut next.clock_24h, false, "12-hour");
                            ui.selectable_value(&mut next.clock_24h, true, "24-hour");
                        });
                    });
                }
                resettable_switch(ui, p, &mut next.show_widgets, factory_settings().show_widgets, "Show Windows Widgets button")
                        .on_hover_text("Reserves space for Windows Widgets when the Windows taskbar Widgets setting is enabled.");
            });
        }
        DesktopPage::Launcher => {
            settings_card(ui, p, "Additional search sources", |ui| {
                resettable_switch(
                    ui,
                    p,
                    &mut next.launcher_settings_search,
                    true,
                    "Search DesktopUI settings",
                );
                resettable_switch(
                    ui,
                    p,
                    &mut next.launcher_windows_settings_search,
                    true,
                    "Search Windows settings",
                );
                resettable_switch(
                    ui,
                    p,
                    &mut next.launcher_recent_first,
                    false,
                    "Prioritize recent apps in launcher",
                );
                resettable_switch(
                    ui,
                    p,
                    &mut next.launcher_group_sources,
                    false,
                    "Group apps by installation type",
                );
                msg(
                    ui,
                    p,
                    "Recent app ordering uses the existing recent applications preference.",
                );
            });

            settings_card(ui, p, "Search and quick actions", |ui| {
                resettable_detail_switch(
                    ui,
                    p,
                    &mut next.quick_calculator,
                    factory_settings().quick_calculator,
                    "Calculator and unit conversions",
                    "Calculate expressions directly in the launcher.",
                    Some(Icon::Sliders),
                );
                ui.separator();
                resettable_detail_switch(
                    ui,
                    p,
                    &mut next.quick_commands,
                    factory_settings().quick_commands,
                    "Quick system commands",
                    "Find supported system actions in launcher search.",
                    Some(Icon::Chevron),
                );
                ui.separator();
                resettable_detail_switch(
                    ui,
                    p,
                    &mut next.recent_documents,
                    factory_settings().recent_documents,
                    "Recent documents from Windows",
                    "Include your recent files in launcher results.",
                    Some(Icon::Refresh),
                );
            });
            settings_card(ui, p, "Search preferences", |ui| {
                setting_heading(
                    ui,
                    p,
                    &mut next.launcher_default_filter,
                    factory_settings().launcher_default_filter,
                    "Default search filter",
                );
                ui.horizontal_wrapped(|ui| {
                    for (value, label) in [(0, "All"), (1, "Apps"), (2, "Files")] {
                        settings_chip_value(ui, p, &mut next.launcher_default_filter, value, label);
                    }
                });
                ui.add_enabled_ui(next.recent_documents, |ui| {
                    setting_heading(
                        ui,
                        p,
                        &mut next.recent_document_limit,
                        factory_settings().recent_document_limit,
                        "Maximum recent documents",
                    );
                    ui.add(Slider::new(
                        &mut next.recent_document_limit,
                        crate::settings::RECENT_LIMIT,
                    ));
                });
            });
            if settings_nav_row(
                ui,
                p,
                catalog::label(catalog::GENERAL, GeneralPage::Shortcuts),
                NavIcon::Sliders,
            ) {
                open_settings_link(ui.ctx(), SettingsTab::System, GeneralPage::Shortcuts);
            }
        }
        DesktopPage::Display => {
            settings_card(ui, p, "Edge spacing", |ui| {
                setting_heading(
                    ui,
                    p,
                    &mut next.dock_margin,
                    factory_settings().dock_margin,
                    "Floating margin",
                );
                ui.add(
                    Slider::new(&mut next.dock_margin, crate::settings::DOCK_MARGIN).suffix(" pt"),
                );
                ui.horizontal_wrapped(|ui| {
                    for (alignment, label) in
                        [(0.0_f32, "Start"), (0.5_f32, "Center"), (1.0_f32, "End")]
                    {
                        if ui.button(label).clicked() {
                            let (x, y) = next.dock_edge.anchor(alignment);
                            next.dock_x = x;
                            next.dock_y = y;
                        }
                    }
                });
            });

            let displays = display_info(ui.ctx());
            settings_card(ui, p, "Connected displays", |ui| {
                if displays.is_empty() {
                    msg(
                        ui,
                        p,
                        &format!(
                            "{} display(s) detected. Refresh to update display details.",
                            monitors
                        ),
                    );
                }
                for (index, display) in displays.iter().enumerate() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!("{}", index + 1))
                                .strong()
                                .size(19.0)
                                .color(p.accent),
                        );
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "{}{}",
                                    display.label,
                                    if display.primary { " (primary)" } else { "" }
                                ))
                                .strong()
                                .color(p.text),
                            );
                            msg(
                                ui,
                                p,
                                &format!(
                                    "{} × {} · {}% scaling · {}",
                                    display.width,
                                    display.height,
                                    display.scale,
                                    if display.refresh_hz > 1 {
                                        format!("{} Hz", display.refresh_hz)
                                    } else {
                                        "Refresh rate unavailable".into()
                                    }
                                ),
                            );
                        });
                    });
                    ui.separator();
                }
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Identify displays").clicked() {
                        out.push(Command::IdentifyDisplays);
                    }
                    if ui.button("Refresh displays").clicked() {
                        out.push(Command::RefreshDisplays);
                    }
                });
            });
            settings_card(ui, p, "Multiple displays", |ui| {
                msg(
                    ui,
                    p,
                    &format!(
                        "{} connected display(s). DesktopUI supports up to three.",
                        monitors
                    ),
                );
                setting_heading(
                    ui,
                    p,
                    &mut next.dock_display_count,
                    factory_settings().dock_display_count,
                    "Number of docks",
                );
                ui.horizontal_wrapped(|ui| {
                    for (count, label) in [(1, "One"), (2, "Two"), (3, "Three")] {
                        settings_chip_value(ui, p, &mut next.dock_display_count, count, label);
                    }
                });
                ui.add_enabled_ui(next.dock_display_count > 1, |ui| {
                    resettable_detail_switch(ui, p, &mut next.per_display_windows, factory_settings().per_display_windows,
                        "Show running windows on their own display", "Pinned apps are shared; running window groups follow their display.", Some(Icon::Sliders));
                    resettable_detail_switch(ui, p, &mut next.cursor_display_only, factory_settings().cursor_display_only,
                        "Only show dock on cursor display", "Applies to configured docks. The main dock remains available if the pointer is on a display without one. Screen-edge reservation is disabled.", None);
                    let extras: Vec<_> = displays.iter().enumerate().filter(|(index,_)| *index != next.monitor)
                        .take(usize::from(next.dock_display_count.saturating_sub(1))).collect();
                    for slot in 0..usize::from(next.dock_display_count.saturating_sub(1)) {
                        let device = extras.get(slot).map(|(_,d)| d.device.as_str()).unwrap_or("");
                        let mut placement = next.extra_placement(device, slot);
                        let before = placement;
                        ui.separator();
                        let title = extras.get(slot).map(|(index,d)| format!("Display {} · {}", index + 1, d.label))
                            .unwrap_or_else(|| format!("Additional dock {} (not connected)", slot + 1));
                        ui.label(RichText::new(title).strong().color(p.text));
                        ui.horizontal_wrapped(|ui| {
                            for edge in DockEdge::ALL {
                                if next.allowed_dock_edge(edge) != edge { continue; }
                                settings_chip_value(ui, p, &mut placement.edge, edge, edge.label());
                            }
                        });
                        ui.label("Position along edge");
                        ui.add(Slider::new(&mut placement.alignment, 0.0..=1.0).show_value(false));
                        let mut custom_size = placement.icon_size.is_some();
                        if ui.checkbox(&mut custom_size, "Independent icon size").changed() {
                            placement.icon_size = custom_size.then_some(next.icon_size);
                        }
                        if let Some(size) = &mut placement.icon_size {
                            ui.add(Slider::new(size, crate::settings::ICON_SIZE).suffix(" pt"));
                        }
                        let mut custom_opacity = placement.opacity.is_some();
                        if ui.checkbox(&mut custom_opacity, "Independent opacity").changed() {
                            placement.opacity = custom_opacity.then_some(next.opacity);
                        }
                        if let Some(opacity) = &mut placement.opacity {
                            ui.add(Slider::new(opacity, crate::settings::OPACITY).suffix("%"));
                        }
                        let mut custom_margin = placement.margin.is_some();
                        if ui.checkbox(&mut custom_margin, "Independent edge margin").changed() {
                            placement.margin = custom_margin.then_some(next.dock_margin);
                        }
                        if let Some(margin) = &mut placement.margin {
                            ui.add(Slider::new(margin, crate::settings::DOCK_MARGIN).suffix(" pt"));
                        }
                        ui.horizontal_wrapped(|ui| {
                            for (value, label) in [(None, "Shared glass"), (Some(true), "Glass"), (Some(false), "Solid")] {
                                settings_chip_value(ui, p, &mut placement.glass, value, label);
                            }
                        });
                        if placement != before { next.set_extra_placement(device, slot, placement); }
                    }
                });
                msg(ui, p, "Extra docks follow connected displays and overlay the desktop. Only the main dock reserves Windows work area.");
            });
            settings_card(ui, p, "Visibility and screen space", |ui| {
                let previous = if next.intelligent_hide {
                    1u8
                } else if next.avoid_window_overlap {
                    2
                } else {
                    0
                };
                let mut policy = previous;
                let defaults = factory_settings();
                let default_policy = if defaults.intelligent_hide {
                    1
                } else if defaults.avoid_window_overlap {
                    2
                } else {
                    0
                };
                setting_heading(ui, p, &mut policy, default_policy, "Dock visibility");
                settings_choice(
                    ui,
                    p,
                    &mut policy,
                    0,
                    "Keep dock visible",
                    "Keep the dock on screen when you use other apps.",
                );
                settings_choice(
                    ui,
                    p,
                    &mut policy,
                    1,
                    "Auto-hide when overlapped",
                    "Hide the dock when windows overlap it, and reveal it at the edge.",
                );
                settings_choice(
                    ui,
                    p,
                    &mut policy,
                    2,
                    "Reserve entire screen edge",
                    "Keep maximized windows away from the dock.",
                );

                if policy != previous {
                    next.intelligent_hide = policy == 1;
                    next.avoid_window_overlap = policy == 2;
                }
                resettable_switch(
                    ui,
                    p,
                    &mut next.fullscreen_hide,
                    factory_settings().fullscreen_hide,
                    "Hide over fullscreen apps",
                );
                if next.intelligent_hide || next.fullscreen_hide {
                    resettable_switch(
                        ui,
                        p,
                        &mut next.foreground_only_hide,
                        factory_settings().foreground_only_hide,
                        "Only hide for the foreground app",
                    );
                    CollapsingHeader::new("Hide and reveal timing").show(ui, |ui| {
                        setting_heading(
                            ui,
                            p,
                            &mut next.reveal_sensitivity,
                            factory_settings().reveal_sensitivity,
                            "Edge reveal sensitivity",
                        );
                        ui.add(
                            Slider::new(
                                &mut next.reveal_sensitivity,
                                crate::settings::EDGE_SENSITIVITY,
                            )
                            .suffix(" px"),
                        );
                        setting_heading(
                            ui,
                            p,
                            &mut next.reveal_delay_ms,
                            factory_settings().reveal_delay_ms,
                            "Reveal delay",
                        );
                        ui.add(Slider::new(&mut next.reveal_delay_ms, 0..=1000).suffix(" ms"));
                        setting_heading(
                            ui,
                            p,
                            &mut next.hide_delay_ms,
                            factory_settings().hide_delay_ms,
                            "Hide delay",
                        );
                        ui.add(Slider::new(&mut next.hide_delay_ms, 0..=1500).suffix(" ms"));
                    });
                }
            });
            settings_card(ui, p, "Screen placement", |ui| {
                resettable_switch(
                    ui,
                    p,
                    &mut next.remember_display_positions,
                    factory_settings().remember_display_positions,
                    "Remember position for each display",
                );
                ui.horizontal_wrapped(|ui| {
                    ui.label("Display");
                    ComboBox::from_id_salt("display_pref")
                        .selected_text(format!("Display {}", next.monitor + 1))
                        .show_ui(ui, |ui| {
                            for n in 0..monitors.max(1) {
                                let suffix = if n == 0 { " (primary)" } else { "" };
                                ui.selectable_value(
                                    &mut next.monitor,
                                    n,
                                    displays
                                        .get(n)
                                        .map(|d| format!("{} · {}{suffix}", n + 1, d.label))
                                        .unwrap_or_else(|| format!("Display {}{suffix}", n + 1)),
                                );
                            }
                        });
                });
                ui.label("Screen edge");
                if next.top_bar_enabled {
                    msg(
                        ui,
                        p,
                        "TopBar is enabled. Disable it under Desktop & Dock > Topbar to use the top edge.",
                    );
                }
                ui.horizontal_wrapped(|ui| {
                    for edge in DockEdge::ALL {
                        if next.allowed_dock_edge(edge) != edge {
                            continue;
                        }
                        if settings_chip(ui, p, next.dock_edge == edge, edge.label()) {
                            next.dock_edge = edge;
                            (next.dock_x, next.dock_y) = edge.anchor(0.5);
                        }
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Reset dock position").clicked() {
                        next.dock_edge = DockEdge::Bottom;
                        (next.dock_x, next.dock_y) = DockEdge::Bottom.anchor(0.5);
                    }
                    if ui
                        .button(format!(
                            "Reset {} preferences",
                            SettingsTab::Appearance.label()
                        ))
                        .clicked()
                    {
                        reset_appearance(next);
                    }
                });
            });
            settings_card(ui, p, "", |ui| dock_appearance_preview(ui, p, next));
        }
    }
}

// Both pages edit the same rule list, keyed by executable rather than label.
fn app_rules(ui: &mut Ui, p: Palette, next: &mut Settings, icons: bool) {
    use crate::settings::AppRule;
    let id = ui.id().with(("app-rule-path", icons));
    let mut path = ui
        .ctx()
        .data_mut(|data| data.get_temp::<String>(id).unwrap_or_default());
    ui.horizontal_wrapped(|ui| {
        ComboBox::from_id_salt(("rule-add-pinned", icons))
            .selected_text("Add pinned app")
            .show_ui(ui, |ui| {
                for pin in &next.pinned {
                    if next.app_rule(&pin.path).is_none()
                        && ui.button(display_name(&pin.path)).clicked()
                    {
                        path = pin.path.to_string_lossy().into_owned();
                        ui.close_menu();
                    }
                }
            });
    });
    ui.horizontal(|ui| {
        ui.add(
            TextEdit::singleline(&mut path)
                .hint_text(RichText::new("Application executable path").color(p.muted))
                .desired_width((ui.available_width() - 64.0).max(80.0)),
        );
        let candidate = PathBuf::from(path.trim().trim_matches('"'));
        if ui
            .add_enabled(
                !candidate.as_os_str().is_empty()
                    && (candidate.is_absolute()
                        || next.pinned.iter().any(|pin| pin.path == candidate))
                    && next.app_rule(&candidate).is_none()
                    && next.app_rules.len() < 128,
                Button::new("Add"),
            )
            .clicked()
        {
            next.app_rules.push(AppRule {
                app: candidate,
                ..AppRule::default()
            });
            path.clear();
        }
    });
    ui.ctx().data_mut(|data| data.insert_temp(id, path));
    if icons {
        msg(ui, p, "Choose a local .ico or .png file. If it is missing or unreadable, the normal app icon is used.");
    } else {
        msg(ui, p, "Rules affect every dock. Hidden apps are not unpinned. Only opt in to file drops for applications that support opening files.");
    }
    let mut remove = None;
    for (index, rule) in next.app_rules.iter_mut().enumerate() {
        ui.push_id(("application-rule", key_of(&rule.app)), |ui| {
            CollapsingHeader::new(display_name(&rule.app)).show(ui, |ui| {
                msg(ui, p, &rule.app.to_string_lossy());
                if icons {
                    let mut icon = rule.icon.to_string_lossy().into_owned();
                    if ui
                        .add(
                            TextEdit::singleline(&mut icon)
                                .hint_text(RichText::new("C:\\Icons\\app.ico").color(p.muted)),
                        )
                        .changed()
                    {
                        rule.icon = PathBuf::from(icon.trim_matches('"'));
                    }
                    let mut custom = rule.magnification.is_some();
                    if ui
                        .checkbox(&mut custom, "Custom hover magnification")
                        .changed()
                    {
                        rule.magnification = custom.then_some(1.35);
                    }
                    if let Some(magnification) = &mut rule.magnification {
                        ui.add(Slider::new(magnification, crate::settings::MAGNIFICATION));
                    }
                    if ui.button("Use original icon").clicked() {
                        rule.icon.clear();
                    }
                } else {
                    resettable_switch(
                        ui,
                        p,
                        &mut rule.hidden,
                        false,
                        "Hide this application from the dock",
                    );
                    resettable_switch(
                        ui,
                        p,
                        &mut rule.separator_before,
                        false,
                        "Separator before app",
                    );
                    resettable_switch(
                        ui,
                        p,
                        &mut rule.tray_shortcut,
                        false,
                        "Show shortcut in system tray",
                    );
                    resettable_switch(
                        ui,
                        p,
                        &mut rule.accept_files,
                        false,
                        "Open dropped files with this app",
                    );
                    ui.label("Pinned app display");
                    ui.horizontal_wrapped(|ui| {
                        for (id, label) in [(0, "All"), (1, "Main"), (2, "Extra 1"), (3, "Extra 2")]
                        {
                            settings_chip_value(ui, p, &mut rule.pin_display, id, label);
                        }
                    });
                    resettable_switch(
                        ui,
                        p,
                        &mut rule.hide_from_launcher,
                        false,
                        "Exclude from launcher app results",
                    );
                    resettable_switch(
                        ui,
                        p,
                        &mut rule.quiet_dock,
                        false,
                        "Reduce dock motion and alerts while this app is focused",
                    );
                    resettable_switch(
                        ui,
                        p,
                        &mut rule.no_previews,
                        false,
                        "Disable live previews while this app is focused",
                    );
                    ui.add_enabled_ui(rule.saved_window.is_some(), |ui| {
                        resettable_switch(
                            ui,
                            p,
                            &mut rule.restore_window_on_open,
                            false,
                            "Restore saved position for new windows",
                        );
                        if ui.button("Forget saved window position").clicked() {
                            rule.saved_window = None;
                            rule.restore_window_on_open = false;
                        }
                    });
                    ui.label("Launcher search alias");
                    ui.add(
                        TextEdit::singleline(&mut rule.launch_alias)
                            .hint_text(RichText::new("e.g. work browser").color(p.muted))
                            .char_limit(48),
                    );
                    ui.label("Click behavior");
                    ui.horizontal_wrapped(|ui| {
                        for (id, label) in [(0, "Default"), (1, "Cycle"), (2, "New instance")] {
                            settings_chip_value(ui, p, &mut rule.click_action, id, label);
                        }
                    });
                    if ui.button("Remove rule").clicked() {
                        remove = Some(index);
                    }
                }
            });
        });
    }
    if let Some(index) = remove {
        next.app_rules.remove(index);
    }
}
pub(super) fn topbar_preferences(ui: &mut Ui, p: Palette, next: &mut Settings) {
    ui.label(RichText::new("Topbar").size(24.0).strong().color(p.text));
    settings_card(ui, p, "Rendering & Compatibility", |ui| {
        resettable_detail_switch(ui, p, &mut next.top_bar_native_beta, false, "Native rendering engine (Beta)", "Direct2D and DirectComposition. Native TopBar artwork with transparent composition. Automatic fallback if native rendering fails.", None);
    });
    settings_card(ui, p, "Visibility & displays", |ui| {
        resettable_detail_switch(
            ui,
            p,
            &mut next.top_bar_enabled,
            true,
            "Enable TopBar",
            "Fits the top edge of each selected display. Turn off to allow a top-mounted dock.",
            None,
        );
        ui.add_enabled_ui(next.top_bar_enabled, |ui| {
            resettable_switch(
                ui,
                p,
                &mut next.top_bar_all_displays,
                true,
                "Show on all configured dock displays",
            );
            let mut always = !next.top_bar_desktop_only;
            resettable_detail_switch(
                ui,
                p,
                &mut always,
                true,
                "Stay visible above applications",
                "Keep the TopBar above normal and snapped windows. Turn off to hide when covered.",
                None,
            );
            next.top_bar_desktop_only = !always;
            ui.add_enabled_ui(!next.top_bar_desktop_only, |ui| {
                resettable_switch(
                    ui,
                    p,
                    &mut next.top_bar_fullscreen,
                    false,
                    "Show over full-screen applications",
                );
            });
        });
    });
    settings_card(ui, p, "Menu items", |ui| {
        ui.add_enabled_ui(next.top_bar_enabled, |ui| {
            resettable_switch(ui, p, &mut next.top_bar_file, true, "File Explorer");
            resettable_switch(ui, p, &mut next.top_bar_media, true, "Media playback");
            if !next.top_bar_media {
                next.media_on_topbar = false;
            }
            resettable_switch(ui, p, &mut next.top_bar_wifi, true, "Internet and Wi-Fi");
            resettable_switch(ui, p, &mut next.top_bar_battery, true, "Battery");
            resettable_switch(ui, p, &mut next.top_bar_search, true, "Search launcher");
            msg(
                ui,
                p,
                "Control Center remains available whenever TopBar is enabled.",
            );
        });
    });
    settings_card(ui, p, "Date & time", |ui| {
        ui.add_enabled_ui(next.top_bar_enabled, |ui| {
            resettable_switch(ui, p, &mut next.top_bar_date, true, "Date");
            resettable_switch(ui, p, &mut next.show_clock, true, "Time");
            ui.add_enabled_ui(next.show_clock, |ui| {
                resettable_switch(ui, p, &mut next.clock_24h, false, "24-hour clock");
            });
        });
    });
}

fn separator_preferences(ui: &mut Ui, p: Palette, next: &mut Settings) {
    resettable_switch(ui, p, &mut next.show_separators, true, "Show separators");
    ui.add_enabled_ui(next.show_separators && !next.lock_dock_layout, |ui| {
        ui.horizontal_wrapped(|ui| {
            settings_chip_value(ui, p, &mut next.smart_separators, true, "Default + custom");
            settings_chip_value(ui, p, &mut next.smart_separators, false, "Custom only");
        });
        if ui.button("Use default layout").on_hover_text("Remove custom separator marks and restore automatic groups").clicked() {
            next.smart_separators = true;
            for rule in &mut next.app_rules { rule.separator_before = false; }
        }
        msg(ui, p, "Choose a pinned app to place a separator before it, or use its right-click menu. Custom-only layout has no automatic app-group separators.");
        let pins = next.pinned.clone();
        for pin in pins {
            let key = crate::types::key_of(&pin.path);
            let mut selected = next.app_rule(&pin.path).is_some_and(|r| r.separator_before);
            if ui.push_id(&key, |ui| ui.checkbox(&mut selected, pin.name.as_str())).inner.changed() {
                if let Some(rule) = next.app_rules.iter_mut().find(|r| crate::types::key_of(&r.app) == key) {
                    rule.separator_before = selected;
                } else if selected && next.app_rules.len() < 128 {
                    next.app_rules.push(crate::settings::AppRule { app: pin.path, separator_before: true, ..Default::default() });
                }
            }
        }
    });
}
