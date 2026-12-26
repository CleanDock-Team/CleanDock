//! App-only launcher. Folders are preference data, not filesystem objects.
use super::*;
use crate::settings::LauncherTile;
use std::collections::HashSet;

fn identity(app: &LauncherEntry) -> String {
    format!("{}\u{1f}{}", key_of(&app.target), app.args)
}

fn is_app(app: &LauncherEntry) -> bool {
    app.target
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
        || app
            .target
            .to_string_lossy()
            .to_ascii_lowercase()
            .starts_with("shell:appsfolder\\")
}

fn merge(saved: &[LauncherTile], apps: &HashMap<String, &LauncherEntry>) -> Vec<LauncherTile> {
    let mut result = saved.to_vec();
    let mut seen = HashSet::new();
    for tile in &result {
        match tile {
            LauncherTile::App(id) => {
                seen.insert(id.clone());
            }
            LauncherTile::Folder { apps, .. } => seen.extend(apps.iter().cloned()),
            LauncherTile::Empty => {}
        }
    }
    let mut new: Vec<_> = apps.iter().filter(|(id, _)| !seen.contains(*id)).collect();
    new.sort_by_key(|(id, app)| (app.name.to_lowercase(), id.to_string()));
    result.extend(
        new.into_iter()
            .map(|(id, _)| LauncherTile::App(id.to_string())),
    );
    result
}

// Shared look for the launcher: frosted surfaces, soft hairlines, one accent.
const ACCENT: Color32 = Color32::from_rgb(217, 217, 217);

fn frost(alpha: u8) -> Color32 {
    veil(f32::from(alpha))
}

/// Pill-shaped translucent buttons and fields for everything inside `ui`.
fn modern_style(ui: &mut Ui) {
    let style = ui.style_mut();
    style.spacing.button_padding = vec2(16.0, 8.0);
    style.spacing.item_spacing.x = 10.0;
    let widgets = &mut style.visuals.widgets;
    for (state, fill, edge) in [
        (&mut widgets.inactive, 22, 28),
        (&mut widgets.hovered, 42, 70),
        (&mut widgets.active, 60, 100),
    ] {
        state.weak_bg_fill = frost(fill);
        state.bg_fill = frost(fill);
        state.bg_stroke = Stroke::new(1.0_f32, frost(edge));
        state.fg_stroke.color = Color32::WHITE;
        state.rounding = 20.0.into();
    }
}

/// Layered translucent rects give a soft drop shadow.
fn soft_shadow(painter: &Painter, rect: Rect, radius: f32, strength: f32) {
    for i in 1..=4 {
        let grow = i as f32 * 2.5;
        painter.rect_filled(
            rect.translate(vec2(0.0, 4.0)).expand(grow),
            radius + grow,
            Color32::from_black_alpha((strength * (15 - i * 3) as f32) as u8),
        );
    }
}

fn launch(app: &LauncherEntry, out: &mut Vec<Command>) {
    out.push(Command::Launch {
        target: app.target.clone(),
        args: app.args.clone(),
    });
}

#[allow(clippy::too_many_arguments)]
pub fn launcher(
    ui: &mut Ui,
    rect: Rect,
    light: bool,
    apps: &[LauncherEntry],
    _files: &FileSearchResult,
    _recent: &[crate::platform::dock_extras::Entry],
    settings: &Settings,
    icons: &HashMap<String, TextureHandle>,
    input: &mut PanelInput,
    loading: bool,
    notice: Option<&str>,
    out: &mut Vec<Command>,
) {
    let mut p = Palette::new(false);
    p.tile = Color32::from_rgba_unmultiplied(255, 255, 255, 35);
    p.border = frost(42);
    p.text = Color32::WHITE;
    p.muted = Color32::from_gray(232);
    let (available, progress) = ui
        .ctx()
        .data(|d| d.get_temp::<(Rect, f32)>(Id::new("primary-launcher-presentation")))
        .unwrap_or((rect, 1.0));
    // Without the blur the backdrop is opaque: a launcher over sharp windows is
    // unreadable and looks like it vanished.
    if let Some(fill) = surface_glass(ui.ctx()) {
        ui.painter().rect_filled(rect, 0.0, fill);
    } else {
        paint_wallpaper(ui, rect);
    }
    // Keep launcher hit testing out of the dock's reserved strip. Wallpaper
    // is painted above on the root, but all launcher widgets use this child.
    let mut launcher_ui = sub_ui(ui, available);
    launcher_ui.set_clip_rect(ui.clip_rect().intersect(available));
    let ui = &mut launcher_ui;
    let bounds = available.shrink2(vec2(32.0, 24.0));
    let mut content = sub_ui(ui, bounds);
    p.apply_settings(&mut content, false);
    modern_style(&mut content);
    content.set_opacity(0.15 + 0.85 * progress);
    let _ = light;
    input.search_kind = SearchKind::Apps;
    let excluded: HashSet<_> = settings
        .app_rules
        .iter()
        .filter(|r| r.hide_from_launcher)
        .map(|r| key_of(&r.app))
        .collect();
    let map: HashMap<_, _> = apps
        .iter()
        .filter(|a| is_app(a) && !excluded.contains(&key_of(&a.target)))
        .map(|a| (identity(a), a))
        .collect();
    // Cache the merged order; invalidate on catalogue, exclusions or layout edits.
    type LayoutCache = (u64, HashSet<String>, Vec<LauncherTile>, Vec<LauncherTile>);
    let cache_id = Id::new("launcher-merged-layout-v1");
    let revision = input.catalogue_revision;
    let mut layout = ui.ctx().data_mut(|data| {
        if let Some((rev, rules, saved, merged)) = data.get_temp::<LayoutCache>(cache_id) {
            if rev == revision && rules == excluded && saved == settings.launcher_layout {
                return merged;
            }
        }
        let merged = merge(&settings.launcher_layout, &map);
        data.insert_temp(
            cache_id,
            (
                revision,
                excluded.clone(),
                settings.launcher_layout.clone(),
                merged.clone(),
            ),
        );
        merged
    });
    let mut changed = false;
    let modal = input.power_menu_open;
    let editable = !settings.lock_dock_layout && !modal;
    if modal {
        content.disable();
        input.launcher_drag = None;
    }
    let search_rect = Rect::from_center_size(
        pos2(bounds.center().x, bounds.top() + 30.0),
        vec2((bounds.width() - 280.0).max(100.0_f32).min(560.0), 52.0),
    );
    let mut search_ui = sub_ui(&mut content, search_rect);
    let focused = ui.memory(|m| m.has_focus(Id::new("launcher-search")));
    let focus = ui
        .ctx()
        .animate_bool_with_time(Id::new("launcher-search-glow"), focused, 0.15);
    soft_shadow(search_ui.painter(), search_rect, 26.0, 0.8);
    search_ui
        .painter()
        .rect_filled(search_rect, 26.0, frost(26 + (focus * 14.0) as u8));
    search_ui
        .painter()
        .rect_stroke(search_rect, 26.0, Stroke::new(1.0_f32, frost(48)));
    if focus > 0.0 {
        search_ui.painter().rect_stroke(
            search_rect,
            26.0,
            Stroke::new(2.0_f32, ACCENT.gamma_multiply(focus)),
        );
    }
    glyph(
        search_ui.painter(),
        pos2(search_rect.left() + 24.0, search_rect.center().y),
        Icon::Search,
        p.text,
    );
    let search = search_ui.put(
        search_rect.shrink2(vec2(48.0, 8.0)),
        TextEdit::singleline(&mut input.search)
            .frame(false)
            .font(FontId::proportional(18.0))
            .id(Id::new("launcher-search"))
            .hint_text(RichText::new("Search applications").color(p.muted)),
    );
    let close = Rect::from_min_size(
        pos2(bounds.right() - 44.0, bounds.top() + 6.0),
        vec2(44.0, 44.0),
    );
    if content
        .put(
            close,
            Button::new(RichText::new("×").size(26.0).color(Color32::WHITE))
                .fill(frost(30))
                .rounding(22.0),
        )
        .on_hover_text("Close launcher")
        .clicked()
        && !modal
    {
        input.power_menu_open = false;
        input.launcher_drag = None;
        out.push(Command::DismissPanel);
        return;
    }
    let refresh = Rect::from_min_size(
        pos2(bounds.right() - 128.0, bounds.top() + 6.0),
        vec2(76.0, 40.0),
    );
    if content.put(refresh, Button::new("Refresh")).clicked() {
        out.push(Command::LauncherRefresh);
    }
    if loading {
        content.painter().text(
            pos2(bounds.center().x, search_rect.bottom() + 12.0),
            Align2::CENTER_TOP,
            "Loading applications...",
            FontId::proportional(13.0),
            p.text,
        );
    }
    if input.autofocus && !modal {
        search.request_focus();
        input.autofocus = false;
    }
    if search.changed() {
        input.launcher_page = 0;
        input.launcher_folder = None;
    }
    let query = input.search.trim();
    let searching = !query.is_empty();
    let mut ranked: Vec<_> = if searching {
        map.values()
            .copied()
            .filter_map(|a| crate::search_ranking::app_rank(&a.name, query).map(|rank| (rank, a)))
            .collect()
    } else {
        Vec::new()
    };
    ranked.sort_by_cached_key(|(rank, a)| (*rank, a.name.to_lowercase()));
    let matches: Vec<_> = ranked.into_iter().map(|(_, a)| a).collect();
    if searching
        && !modal
        && (search.has_focus() || search.lost_focus())
        && ui.input(|i| i.key_pressed(Key::Enter))
    {
        if let Some(app) = matches.first() {
            launch(app, out);
        }
    }
    let mut folder = input
        .launcher_folder
        .filter(|i| matches!(layout.get(*i), Some(LauncherTile::Folder { .. })));
    if searching {
        folder = None;
    }
    let header = if folder.is_some() {
        search_rect.bottom() + 12.0
    } else {
        bounds.top() + 6.0
    };
    let toolbar = Rect::from_min_size(
        pos2(bounds.left(), header),
        vec2(
            if folder.is_some() {
                bounds.width()
            } else {
                140.0
            },
            44.0,
        ),
    );
    let mut tools = sub_ui(&mut content, toolbar);
    tools.horizontal(|ui| {
        if let Some(index) = folder {
            if ui.button("‹  Back").clicked() {
                folder = None;
                input.launcher_page = 0;
            }
            if let Some(LauncherTile::Folder { name, .. }) = layout.get_mut(index) {
                if editable {
                    changed |= ui
                        .add(
                            TextEdit::singleline(name)
                                .char_limit(80)
                                .desired_width(160.0),
                        )
                        .changed();
                } else {
                    ui.label(name.as_str());
                }
            }
        } else {
            if editable
                && !searching
                && ui
                    .add_sized([108.0, 40.0], Button::new("+  New folder").rounding(20.0))
                    .clicked()
            {
                layout.push(LauncherTile::Folder {
                    name: "New folder".into(),
                    apps: Vec::new(),
                });
                folder = Some(layout.len() - 1);
                input.launcher_page = 0;
                changed = true;
            }
        }
        if let Some(n) = notice {
            ui.label(n);
        }
    });
    let grid = Rect::from_min_max(
        pos2(
            bounds.left() + 24.0,
            search_rect.bottom() + if folder.is_some() { 68.0 } else { 24.0 },
        ),
        pos2(bounds.right() - 24.0, bounds.bottom() - 64.0),
    );
    let columns = (grid.width() / 150.0).floor().max(1.0_f32) as usize;
    let rows = (grid.height() / 150.0).floor().max(1.0_f32) as usize;
    let capacity = columns * rows;
    let visible: Vec<(usize, LauncherTile)> = if searching {
        matches
            .iter()
            .enumerate()
            .map(|(i, a)| (i, LauncherTile::App(identity(a))))
            .collect()
    } else if let Some(index) = folder {
        match &layout[index] {
            LauncherTile::Folder { apps, .. } => apps
                .iter()
                .enumerate()
                .filter(|(_, id)| map.contains_key(*id))
                .map(|(i, id)| (i, LauncherTile::App(id.clone())))
                .collect(),
            _ => Vec::new(),
        }
    } else {
        layout
            .iter()
            .enumerate()
            .filter(|(_, tile)| match tile {
                LauncherTile::App(id) => map.contains_key(id),
                _ => true,
            })
            .map(|(i, t)| (i, t.clone()))
            .collect()
    };
    // While dragging, offer one blank page after the last one.
    let spare = usize::from(input.launcher_drag.is_some() && folder.is_none() && !searching);
    let pages = visible.len().div_ceil(capacity).max(1) + spare;
    input.launcher_page = input.launcher_page.min(pages - 1);
    let delta = ui.input(|i| i.raw_scroll_delta);
    if !modal
        && grid.contains(ui.input(|i| i.pointer.hover_pos()).unwrap_or(Pos2::ZERO))
        && delta.x.abs().max(delta.y.abs()) > 3.0
        && input
            .launcher_scroll_at
            .is_none_or(|t| t.elapsed().as_millis() > 180)
    {
        let d = if delta.x.abs() > delta.y.abs() {
            delta.x
        } else {
            delta.y
        };
        input.launcher_page = if d < 0.0 {
            (input.launcher_page + 1).min(pages - 1)
        } else {
            input.launcher_page.saturating_sub(1)
        };
        input.launcher_scroll_at = Some(std::time::Instant::now());
    }
    if searching && visible.is_empty() && !loading {
        content.painter().text(
            grid.center(),
            Align2::CENTER_CENTER,
            format!("No applications match \u{201c}{query}\u{201d}"),
            FontId::proportional(17.0),
            frost(190),
        );
    }
    // Load the neighbouring pages' icons early so turning a page shows no placeholders.
    for page in [input.launcher_page + 1, input.launcher_page.wrapping_sub(1)] {
        let neighbours = visible
            .iter()
            .skip(page.saturating_mul(capacity))
            .take(capacity);
        for (_, tile) in neighbours {
            if let LauncherTile::App(id) = tile {
                if let Some(app) = map.get(id) {
                    if !icons.contains_key(&key_of(&app.target)) {
                        out.push(Command::RequestIcon(app.target.clone()));
                    }
                }
            }
        }
    }
    let mut target = None;
    let mut combine = false;
    let mut move_to_folder = None;
    let mut remove_from_folder = None;
    let mut dissolve = None;
    let width = grid.width() / columns as f32;
    let height = grid.height() / rows as f32;
    let page = input.launcher_page as f32;
    let shown = ui.ctx().animate_value_with_time(
        Id::new("launcher-page-slide"),
        page,
        if settings.animations { 0.30 } else { 0.0 },
    );
    // Fast start, gentle arrival; the incoming page fades in as it settles.
    let left = (page - shown).clamp(-1.0, 1.0).powi(3);
    let slide = vec2(left * 110.0, (1.0 - progress) * 18.0);
    let mut tiles = sub_ui(&mut content, grid);
    tiles.multiply_opacity(1.0 - 0.85 * left.abs());
    for (slot, (index, tile)) in visible
        .iter()
        .skip(input.launcher_page * capacity)
        .take(capacity)
        .enumerate()
    {
        let cell = Rect::from_min_size(
            grid.min
                + vec2(
                    (slot % columns) as f32 * width,
                    (slot / columns) as f32 * height,
                )
                + slide,
            vec2(width, height),
        )
        .shrink(4.0);
        if matches!(tile, LauncherTile::Empty) {
            continue;
        }
        let r = tiles.interact(
            cell,
            Id::new(("launcher-grid", folder, *index, searching)),
            Sense::click_and_drag(),
        );
        // Ease hover in and out; the icon lifts and grows slightly.
        let lit = r.hovered() || r.dragged() || r.has_focus();
        let hover = tiles.ctx().animate_bool_with_time_and_easing(
            r.id.with("hover"),
            lit,
            0.16,
            eframe::egui::emath::easing::cubic_out,
        );
        if hover > 0.0 {
            tiles
                .painter()
                .rect_filled(cell, 20.0, frost((hover * 30.0) as u8));
            tiles.painter().rect_stroke(
                cell,
                20.0,
                Stroke::new(1.0_f32, frost((hover * 40.0) as u8)),
            );
        }
        if r.has_focus() {
            focus_ring(tiles.painter(), cell, 20.0, p);
        }
        // Matches the Enter key, which launches the first search result.
        if searching && slot == 0 && input.launcher_page == 0 {
            tiles
                .painter()
                .rect_stroke(cell, 20.0, Stroke::new(1.5_f32, ACCENT));
        }
        let icon_size = 72.0_f32
            .min((cell.height() - 44.0).max(8.0))
            .min(cell.width().max(8.0));
        let resting = Rect::from_center_size(
            pos2(cell.center().x, cell.center().y - 15.0),
            vec2(icon_size, icon_size),
        );
        let image = Rect::from_center_size(
            resting.center() - vec2(0.0, hover * 2.0),
            resting.size() * (1.0 + hover * 0.07),
        );
        let label = Rect::from_min_max(
            pos2(cell.left() + 6.0, resting.bottom() + 10.0),
            pos2(cell.right() - 6.0, resting.bottom() + 32.0),
        );
        match tile {
            LauncherTile::Empty => {}
            LauncherTile::App(id) => {
                if let Some(app) = map.get(id) {
                    app_icon(
                        &tiles,
                        p,
                        image,
                        &app.name,
                        &app.target,
                        icons,
                        IconShape::Native,
                        out,
                    );
                    modern_label(tiles.painter(), label, &app.name, p);
                    if !modal && r.clicked() {
                        launch(app, out);
                    }
                    if editable && !searching {
                        r.context_menu(|ui| {
                            if folder.is_some() {
                                if ui.button("Move out of folder").clicked() {
                                    remove_from_folder = Some(*index);
                                    ui.close_menu();
                                }
                            } else {
                                for (j, t) in layout.iter().enumerate() {
                                    if let LauncherTile::Folder { name, .. } = t {
                                        if ui.button(format!("Move to {name}")).clicked() {
                                            move_to_folder = Some((*index, j));
                                            ui.close_menu();
                                        }
                                    }
                                }
                            }
                            if ui.button("Pin to dock").clicked() {
                                out.push(Command::PinApp {
                                    name: app.name.clone(),
                                    target: app.target.clone(),
                                    args: app.args.clone(),
                                });
                                ui.close_menu();
                            }
                        });
                    }
                    r.clone().on_hover_text(&app.name);
                }
            }
            LauncherTile::Folder { name, apps } => {
                let size = image.width();
                let radius = size * 0.28;
                soft_shadow(tiles.painter(), image, radius, 0.7);
                tiles.painter().rect_filled(image, radius, frost(44));
                tiles
                    .painter()
                    .rect_stroke(image, radius, Stroke::new(1.0_f32, p.border));
                for (j, id) in apps
                    .iter()
                    .filter(|id| map.contains_key(*id))
                    .take(4)
                    .enumerate()
                {
                    let app = map[id];
                    let mini = Rect::from_min_size(
                        image.min
                            + vec2(
                                size * (0.12 + (j % 2) as f32 * 0.42),
                                size * (0.12 + (j / 2) as f32 * 0.42),
                            ),
                        Vec2::splat(size * 0.34),
                    );
                    app_icon(
                        &tiles,
                        p,
                        mini,
                        &app.name,
                        &app.target,
                        icons,
                        IconShape::Native,
                        out,
                    );
                }
                modern_label(tiles.painter(), label, name, p);
                if !modal && r.clicked() {
                    folder = Some(*index);
                    input.launcher_page = 0;
                }
                if editable {
                    r.context_menu(|ui| {
                        if ui.button("Ungroup folder").clicked() {
                            dissolve = Some(*index);
                            ui.close_menu();
                        }
                    });
                }
            }
        }
        if editable && !searching {
            if r.drag_started() {
                input.launcher_drag = Some(*index);
            }
            if ui
                .input(|i| i.pointer.hover_pos())
                .is_some_and(|pos| cell.contains(pos))
            {
                combine = image
                    .expand(5.0)
                    .contains(ui.input(|i| i.pointer.hover_pos()).unwrap_or(Pos2::ZERO));
                if input.launcher_drag.is_some_and(|from| from != *index) {
                    tiles
                        .painter()
                        .rect_filled(cell, 20.0, ACCENT.gamma_multiply(0.14));
                    tiles
                        .painter()
                        .rect_stroke(cell, 20.0, Stroke::new(2.0_f32, ACCENT));
                }
            }
        }
    }
    // The hovered grid position, occupied or not.
    if input.launcher_drag.is_some() {
        if let Some(pos) = ui
            .input(|i| i.pointer.hover_pos())
            .filter(|pos| grid.contains(*pos))
        {
            let column = (((pos.x - grid.left()) / width) as usize).min(columns - 1);
            let row = (((pos.y - grid.top()) / height) as usize).min(rows - 1);
            let slot = row * columns + column;
            target = Some(input.launcher_page * capacity + slot);
            if visible
                .get(input.launcher_page * capacity + slot)
                .is_none_or(|(_, t)| matches!(t, LauncherTile::Empty))
            {
                let cell = Rect::from_min_size(
                    grid.min + vec2(column as f32 * width, row as f32 * height),
                    vec2(width, height),
                );
                tiles
                    .painter()
                    .rect_stroke(cell.shrink(4.0), 20.0, Stroke::new(2.0_f32, ACCENT));
            }
        }
    }
    if let Some(from) = input.launcher_drag {
        if let Some(pos) = ui.input(|i| i.pointer.hover_pos()) {
            if let Some((_, LauncherTile::App(id))) = visible.iter().find(|(i, _)| *i == from) {
                if let Some(app) = map.get(id) {
                    let ghost = Rect::from_center_size(pos, Vec2::splat(76.0));
                    let painter = ui.ctx().layer_painter(LayerId::new(
                        Order::Foreground,
                        Id::new("launcher-drag-preview"),
                    ));
                    soft_shadow(&painter, ghost, 20.0, 1.0);
                    if let Some(icon) = icons.get(&key_of(&app.target)) {
                        painter.image(
                            icon.id(),
                            ghost,
                            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                            Color32::from_white_alpha(210),
                        );
                    }
                    ui.ctx().request_repaint();
                }
            }
        }
    }
    if ui.input(|i| i.pointer.primary_released()) {
        if let (Some(from), Some(slot)) = (input.launcher_drag.take(), target) {
            // Folder creation stays a same-page gesture; across pages icons trade places.
            let same_page = visible
                .iter()
                .position(|(i, _)| *i == from)
                .is_some_and(|p| p / capacity == slot / capacity);
            let to = visible.get(slot).map(|(i, _)| *i);
            if to.is_none() && editable && !searching {
                if let Some(index) = folder {
                    if let LauncherTile::Folder { apps, .. } = &mut layout[index] {
                        if from < apps.len() {
                            let id = apps.remove(from);
                            apps.push(id);
                            changed = true;
                        }
                    }
                } else if from < layout.len() {
                    let moved = std::mem::replace(&mut layout[from], LauncherTile::Empty);
                    for _ in visible.len()..slot {
                        layout.push(LauncherTile::Empty);
                    }
                    layout.push(moved);
                    changed = true;
                }
            }
            if let Some(to) = to.filter(|to| *to != from && editable && !searching) {
                if let Some(index) = folder {
                    if let LauncherTile::Folder { apps, .. } = &mut layout[index] {
                        if from < apps.len() && to < apps.len() {
                            apps.swap(from, to);
                            changed = true;
                        }
                    }
                } else if from < layout.len() && to < layout.len() {
                    if matches!(layout[from], LauncherTile::App(_))
                        && matches!(layout[to], LauncherTile::Folder { .. })
                    {
                        move_to_folder = Some((from, to));
                    } else if combine && same_page {
                        if let (LauncherTile::App(a), LauncherTile::App(b)) =
                            (layout[from].clone(), layout[to].clone())
                        {
                            layout[to] = LauncherTile::Folder {
                                name: "New folder".into(),
                                apps: vec![b, a],
                            };
                            layout.remove(from);
                            changed = true;
                        } else {
                            layout.swap(from, to);
                            changed = true;
                        }
                    } else {
                        layout.swap(from, to);
                        changed = true;
                    }
                }
            }
        }
    }
    if let Some((from, to)) = move_to_folder {
        if from != to && from < layout.len() && to < layout.len() {
            if let LauncherTile::App(id) = layout[from].clone() {
                if let LauncherTile::Folder { apps, .. } = &mut layout[to] {
                    apps.push(id);
                    layout.remove(from);
                    changed = true;
                }
            }
        }
    }
    if let (Some(index), Some(member)) = (folder, remove_from_folder) {
        if let LauncherTile::Folder { apps, .. } = &mut layout[index] {
            if member < apps.len() {
                let id = apps.remove(member);
                layout.push(LauncherTile::App(id));
                changed = true;
            }
        }
    }
    if let Some(index) = dissolve {
        if let LauncherTile::Folder { apps, .. } = layout.remove(index) {
            layout.splice(index..index, apps.into_iter().map(LauncherTile::App));
            changed = true;
        }
    }
    input.launcher_folder = folder;
    while matches!(layout.last(), Some(LauncherTile::Empty)) {
        layout.pop();
    }
    if changed && editable {
        out.push(Command::LauncherLayout(layout));
    }
    let dots = Rect::from_center_size(
        pos2(bounds.center().x, bounds.bottom() - 22.0),
        vec2(bounds.width().min(320.0), 44.0),
    );
    let mut nav = sub_ui(&mut content, dots);
    let window = ((dots.width() - 88.0) / 20.0).floor().max(1.0_f32) as usize;
    let start = input
        .launcher_page
        .saturating_sub(window / 2)
        .min(pages.saturating_sub(window));
    let end = (start + window).min(pages);
    let total = (end - start) as f32 * 20.0 + 92.0;
    let x = dots.center().x - total / 2.0;
    let y = dots.center().y;
    // Resting a dragged icon on an arrow turns the page.
    if input.launcher_drag.is_some()
        && input
            .launcher_scroll_at
            .is_none_or(|t| t.elapsed().as_millis() > 700)
    {
        if let Some(pos) = ui.input(|i| i.pointer.hover_pos()) {
            let arrow = |cx: f32| Rect::from_center_size(pos2(cx, y), vec2(40.0, 40.0));
            if arrow(x + 20.0).contains(pos) && input.launcher_page > 0 {
                input.launcher_page -= 1;
                input.launcher_scroll_at = Some(std::time::Instant::now());
            } else if arrow(x + total - 20.0).contains(pos) && input.launcher_page + 1 < pages {
                input.launcher_page += 1;
                input.launcher_scroll_at = Some(std::time::Instant::now());
            }
        }
    }
    if pages > 1 {
        if nav
            .put(
                Rect::from_center_size(pos2(x + 20.0, y), vec2(40.0, 40.0)),
                Button::new(RichText::new("‹").size(24.0).color(Color32::WHITE))
                    .fill(Color32::from_black_alpha(150))
                    .rounding(20.0),
            )
            .clicked()
        {
            input.launcher_page = input.launcher_page.saturating_sub(1);
        }
        for page in start..end {
            let center = pos2(x + 56.0 + (page - start) as f32 * 20.0, y);
            let hit = Rect::from_center_size(center, vec2(20.0, 36.0));
            let response = nav.interact(hit, Id::new(("modern-page", page)), Sense::click());
            let active = page == input.launcher_page;
            let grow =
                nav.ctx()
                    .animate_bool_with_time(Id::new(("modern-page-dot", page)), active, 0.18);
            let fill = if active {
                Color32::WHITE
            } else if response.hovered() {
                frost(200)
            } else {
                frost(90)
            };
            nav.painter().rect_filled(
                Rect::from_center_size(center, vec2(7.0 + grow * 11.0, 7.0)),
                4.0,
                fill,
            );
            if response.clicked() {
                input.launcher_page = page;
            }
        }
        if nav
            .put(
                Rect::from_center_size(pos2(x + total - 20.0, y), vec2(40.0, 40.0)),
                Button::new(RichText::new("›").size(24.0).color(Color32::WHITE))
                    .fill(Color32::from_black_alpha(150))
                    .rounding(20.0),
            )
            .clicked()
        {
            input.launcher_page = (input.launcher_page + 1).min(pages - 1);
        }
    }
    let footer_rect = Rect::from_min_max(pos2(bounds.left(), bounds.bottom() - 44.0), bounds.max);
    let mut footer = sub_ui(&mut content, footer_rect);
    let before = out.len();
    let button = Rect::from_center_size(
        pos2(bounds.right() - 22.0, bounds.bottom() - 22.0),
        vec2(44.0, 44.0),
    );
    if footer
        .put(
            Rect::from_min_size(footer_rect.min, vec2(92.0, 40.0)),
            Button::new("Settings").rounding(20.0),
        )
        .clicked()
    {
        out.push(Command::Settings);
    }
    if footer
        .put(
            Rect::from_min_size(footer_rect.min + vec2(102.0, 0.0), vec2(144.0, 40.0)),
            Button::new("Windows settings").rounding(20.0),
        )
        .clicked()
    {
        out.push(Command::Uri(uri::SETTINGS));
    }
    let power = footer
        .put(button, Button::new("").fill(frost(30)).rounding(22.0))
        .on_hover_text("Power options");
    let center = button.center();
    let stroke = Stroke::new(2.0_f32, Color32::WHITE);
    let arc: Vec<Pos2> = (0..=32)
        .map(|i| {
            let angle =
                -std::f32::consts::FRAC_PI_4 + i as f32 / 32.0 * (std::f32::consts::PI * 1.5);
            center + vec2(angle.cos(), angle.sin()) * 8.0
        })
        .collect();
    ui.painter().add(eframe::egui::Shape::line(arc, stroke));
    ui.painter().line_segment(
        [center + vec2(0.0, -11.0), center + vec2(0.0, -1.0)],
        stroke,
    );
    if !modal && power.clicked() {
        out.push(Command::PowerMenu);
    }
    if out.len() > before
        && matches!(out.last(), Some(Command::PowerMenu))
        && launcher_power_rect(bounds, button).is_some()
    {
        out.pop();
        input.power_menu_open = true;
    }
    if input.power_menu_open {
        if let Some(menu) = launcher_power_rect(bounds, button) {
            if modal
                && ui.input(|i| {
                    i.key_pressed(Key::Escape)
                        || (i.pointer.any_pressed()
                            && i.pointer
                                .interact_pos()
                                .is_some_and(|pos| !menu.contains(pos)))
                })
            {
                input.power_menu_open = false;
            } else if let Some(action) = {
                // Solid light menu with black text; the glass tile was unreadable.
                let mut solid = p;
                solid.tile = Color32::from_rgb(245, 246, 248);
                solid.border = Color32::from_rgb(208, 214, 226);
                solid.text = Color32::BLACK;
                solid.muted = Color32::from_rgb(95, 98, 106);
                launcher_power_popup(ui, solid, menu, !modal)
            } {
                input.power_menu_open = false;
                out.push(Command::PowerAction(action));
            }
        } else {
            input.power_menu_open = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn app_only_filter_excludes_documents_and_folders() {
        for (target, expected) in [
            ("C:/test.exe", true),
            ("C:/test.pdf", false),
            ("C:/folder", false),
            ("shell:AppsFolder\\Example!App", true),
        ] {
            assert_eq!(
                is_app(&LauncherEntry {
                    name: "Test".into(),
                    target: PathBuf::from(target),
                    args: String::new()
                }),
                expected
            );
        }
    }
    #[test]
    fn saved_folder_members_are_not_duplicated() {
        let app = LauncherEntry {
            name: "Test".into(),
            target: PathBuf::from("test.exe"),
            args: String::new(),
        };
        let id = identity(&app);
        let map = HashMap::from([(id.clone(), &app)]);
        let saved = vec![LauncherTile::Folder {
            name: "Tools".into(),
            apps: vec![id],
        }];
        assert_eq!(merge(&saved, &map), saved);
    }
}

// Decode and blur away from the UI thread; keep the last good texture during refresh.
#[cfg(windows)]
fn wallpaper_path() -> Option<std::path::PathBuf> {
    #[link(name = "user32")]
    extern "system" {
        fn SystemParametersInfoW(
            action: u32,
            param: u32,
            data: *mut std::ffi::c_void,
            flags: u32,
        ) -> i32;
    }
    let mut buf = vec![0u16; 32768];
    let ok = unsafe { SystemParametersInfoW(0x0073, buf.len() as u32, buf.as_mut_ptr().cast(), 0) };
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    if ok == 0 || end == 0 {
        return None;
    }
    use std::os::windows::ffi::OsStringExt;
    Some(std::path::PathBuf::from(std::ffi::OsString::from_wide(
        &buf[..end],
    )))
}
#[cfg(not(windows))]
fn wallpaper_path() -> Option<std::path::PathBuf> {
    None
}

#[derive(Default)]
struct WallpaperCache {
    texture: Option<TextureHandle>,
    source: Option<(std::path::PathBuf, Option<std::time::SystemTime>)>,
    checked: Option<std::time::Instant>,
    pending: Option<
        std::sync::mpsc::Receiver<
            Option<(
                (std::path::PathBuf, Option<std::time::SystemTime>),
                eframe::egui::ColorImage,
            )>,
        >,
    >,
}
thread_local! {
    static WALLPAPER: std::cell::RefCell<WallpaperCache> = std::cell::RefCell::new(WallpaperCache::default());
}
pub fn preload_launcher_wallpaper(ctx: &Context) {
    WALLPAPER.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(rx) = cache.pending.take() {
            match rx.try_recv() {
                Ok(Some((source, pixels))) => {
                    cache.texture = Some(ctx.load_texture(
                        "launcher-wallpaper",
                        pixels,
                        eframe::egui::TextureOptions::LINEAR,
                    ));
                    cache.source = Some(source);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => cache.pending = Some(rx),
                _ => {}
            }
        }
        if cache.pending.is_none() && cache.checked.is_none_or(|t| t.elapsed().as_secs() >= 5) {
            cache.checked = Some(std::time::Instant::now());
            let previous = cache.source.clone();
            let (tx, rx) = std::sync::mpsc::channel();
            cache.pending = Some(rx);
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let result = (|| {
                    let path = wallpaper_path()?;
                    let stamp = std::fs::metadata(&path)
                        .ok()
                        .and_then(|m| m.modified().ok());
                    let source = (path, stamp);
                    if previous.as_ref() == Some(&source) {
                        return None;
                    }
                    let decoded = image::ImageReader::open(&source.0)
                        .ok()?
                        .with_guessed_format()
                        .ok()?
                        .decode()
                        .ok()?;
                    let blurred = decoded.thumbnail(960, 960).blur(18.0).to_rgb8();
                    let size = [blurred.width() as usize, blurred.height() as usize];
                    Some((
                        source,
                        eframe::egui::ColorImage::from_rgb(size, blurred.as_raw()),
                    ))
                })();
                let _ = tx.send(result);
                ctx.request_repaint();
            });
        }
    });
    ctx.request_repaint_after(std::time::Duration::from_secs(5));
}
fn paint_wallpaper(ui: &Ui, rect: Rect) {
    WALLPAPER.with(|cache| {
        let cache = cache.borrow();
        if let Some(texture) = &cache.texture {
            let size = texture.size_vec2();
            let ratio = (rect.width() / rect.height().max(1.0)) / (size.x / size.y.max(1.0));
            let uv = if ratio > 1.0 {
                let h = 1.0 / ratio;
                Rect::from_min_max(pos2(0.0, (1.0 - h) / 2.0), pos2(1.0, (1.0 + h) / 2.0))
            } else {
                Rect::from_min_max(
                    pos2((1.0 - ratio) / 2.0, 0.0),
                    pos2((1.0 + ratio) / 2.0, 1.0),
                )
            };
            ui.painter().image(texture.id(), rect, uv, Color32::WHITE);
            ui.painter()
                .rect_filled(rect, 0.0, Color32::from_black_alpha(70));
        } else {
            ui.painter()
                .rect_filled(rect, 0.0, Color32::from_rgb(28, 32, 46));
        }
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs(5));
    });
}
fn modern_label(painter: &Painter, rect: Rect, name: &str, p: Palette) {
    if !rect.is_positive() {
        return;
    }
    let galley = painter.layout_no_wrap(name.to_owned(), FontId::proportional(14.0), p.text);
    if galley.size().x <= rect.width() {
        let pos = rect.center() - galley.size() / 2.0;
        let shadow = painter.layout_no_wrap(
            name.to_owned(),
            FontId::proportional(14.0),
            Color32::from_black_alpha(140),
        );
        painter.galley(pos + vec2(0.0, 1.0), shadow, Color32::BLACK);
        painter.galley(pos, galley, p.text);
    } else {
        fitted(painter, rect, name, 14.0, p.text);
    }
}
