//! Window/click target geometry is deliberately independent of appearance preferences.
//! Compact native canvas sized for the entire animation envelope; slider
//! changes cannot shift the native window or the frozen popup.
use eframe::egui::{pos2, vec2, Pos2, Rect, Vec2};
/// Position is normalized over the free travel of the actual dock rectangle.
/// 0/1 are the safe left/right or top/bottom edges; 0.5 centers it.
pub fn dock_rect(screen: Rect, size: Vec2, x: f32, y: f32) -> Rect {
    let margin = 6.;
    let size = vec2(
        size.x.min((screen.width() - 2. * margin).max(1.)),
        size.y.min((screen.height() - 2. * margin).max(1.)),
    );
    let travel = vec2(
        (screen.width() - size.x - 2. * margin).max(0.),
        (screen.height() - size.y - 2. * margin).max(0.),
    );
    Rect::from_min_size(
        screen.min
            + vec2(
                margin + travel.x * x.clamp(0., 1.),
                margin + travel.y * y.clamp(0., 1.),
            ),
        size,
    )
}
/// Preserve alignment along the edge, while allowing a separate edge gap.
pub fn dock_rect_margin(
    screen: Rect,
    size: Vec2,
    x: f32,
    y: f32,
    edge: crate::settings::DockEdge,
    margin: f32,
) -> Rect {
    use crate::settings::DockEdge::*;
    let rect = dock_rect(screen, size, x, y);
    let gap = margin.clamp(0.0, 36.0);
    let cross = if edge.vertical() {
        screen.width() - rect.width()
    } else {
        screen.height() - rect.height()
    };
    let delta = gap.min(cross.max(0.0)) - 6.0;
    let offset = match edge {
        Top => vec2(0.0, delta),
        Bottom => vec2(0.0, -delta),
        Left => vec2(delta, 0.0),
        Right => vec2(-delta, 0.0),
    };
    rect.translate(offset).translate(vec2(
        (screen.left() - (rect.left() + offset.x)).max(0.0)
            - ((rect.right() + offset.x) - screen.right()).max(0.0),
        (screen.top() - (rect.top() + offset.y)).max(0.0)
            - ((rect.bottom() + offset.y) - screen.bottom()).max(0.0),
    ))
}

pub fn position_for_center(screen: Rect, size: Vec2, center: eframe::egui::Pos2) -> (f32, f32) {
    let margin = 6.;
    let origin = screen.min + vec2(margin, margin) + size / 2.;
    let travel = screen.size() - size - vec2(margin * 2., margin * 2.);
    let x = if travel.x > 0. {
        ((center.x - origin.x) / travel.x).clamp(0., 1.)
    } else {
        0.5
    };
    let y = if travel.y > 0. {
        ((center.y - origin.y) / travel.y).clamp(0., 1.)
    } else {
        1.
    };
    (x, y)
}
pub fn transpose_rect(rect: Rect) -> Rect {
    Rect::from_min_max(
        pos2(rect.top(), rect.left()),
        pos2(rect.bottom(), rect.right()),
    )
}

pub fn nearest_edge(screen: Rect, p: eframe::egui::Pos2) -> crate::settings::DockEdge {
    use crate::settings::DockEdge::*;
    [
        (Top, (p.y - screen.top()).abs()),
        (Bottom, (screen.bottom() - p.y).abs()),
        (Left, (p.x - screen.left()).abs()),
        (Right, (screen.right() - p.x).abs()),
    ]
    .into_iter()
    .min_by(|a, b| a.1.total_cmp(&b.1))
    .map(|a| a.0)
    .unwrap_or(Bottom)
}

/// Space between the dock and a panel opened from it.
pub const POPUP_GAP: f32 = 10.0;

pub fn side_popup(screen: Rect, anchor: Rect, left_dock: bool, width: f32, height: f32) -> Rect {
    let top = (anchor.center().y - height / 2.0).clamp(
        screen.top() + 4.0,
        (screen.bottom() - height - 4.0).max(screen.top() + 4.0),
    );
    let h = height.min((screen.bottom() - top - 4.0).max(1.0));
    let (left, right) = if left_dock {
        let l = (anchor.right() + POPUP_GAP).min(screen.right() - 5.0);
        (l, (l + width).min(screen.right() - 4.0))
    } else {
        let r = (anchor.left() - POPUP_GAP).max(screen.left() + 5.0);
        ((r - width).max(screen.left() + 4.0), r)
    };
    Rect::from_min_max(pos2(left, top), pos2(right, top + h))
}

/// Where a panel ends up after the user dragged it by `offset`: always whole on
/// the screen, and beside the dock instead of on top of it.
pub fn moved_popup(screen: Rect, dock: Rect, base: Rect, offset: Vec2) -> Rect {
    if offset == Vec2::ZERO {
        return base;
    }
    let area = screen.shrink(4.0);
    let at = |min: Pos2| {
        Rect::from_min_size(
            pos2(
                min.x
                    .clamp(area.left(), (area.right() - base.width()).max(area.left())),
                min.y
                    .clamp(area.top(), (area.bottom() - base.height()).max(area.top())),
            ),
            base.size(),
        )
    };
    let moved = at(base.min + offset);
    let keep = dock.expand(POPUP_GAP);
    let clear = |r: &Rect| !r.shrink(0.5).intersects(keep);
    if clear(&moved) {
        return moved;
    }
    [
        pos2(moved.left(), keep.top() - moved.height()),
        pos2(moved.left(), keep.bottom()),
        pos2(keep.left() - moved.width(), moved.top()),
        pos2(keep.right(), moved.top()),
    ]
    .into_iter()
    .map(at)
    .filter(clear)
    .min_by(|a, b| {
        let distance = |r: &Rect| r.min.distance(moved.min);
        distance(a).total_cmp(&distance(b))
    })
    .unwrap_or(base)
}

/// Place a fixed-size flyout above or below a frozen dock anchor, fitting it
/// within the selected monitor even when the dock is dragged to an edge.
pub fn dock_popup(screen: Rect, anchor: Rect, x: Option<f32>, width: f32, height: f32) -> Rect {
    let w = width.min((screen.width() - 16.).max(1.));
    let left = x.unwrap_or(anchor.right() - w).clamp(
        screen.left() + 8.,
        (screen.right() - w - 8.).max(screen.left() + 8.),
    );
    let above = (anchor.top() - POPUP_GAP).max(screen.top() + 4.);
    let below = (anchor.bottom() + POPUP_GAP).min(screen.bottom() - 4.);
    let above_space = (above - screen.top() - 4.).max(0.);
    let below_space = (screen.bottom() - 4. - below).max(0.);
    if above_space >= height || above_space >= below_space {
        Rect::from_min_max(
            pos2(left, (above - height).max(screen.top() + 4.)),
            pos2(left + w, above),
        )
    } else {
        Rect::from_min_max(
            pos2(left, below),
            pos2(left + w, (below + height).min(screen.bottom() - 4.)),
        )
    }
}
/// The envelope is based on the largest supported icon size, not the
/// animation's current size. A larger normalized rect contains smaller ones
/// at the same position. Only active drag or compatibility mode needs the full monitor.
pub fn compact_canvas(
    screen: Rect,
    width: f32,
    x: f32,
    y: f32,
    popup: Option<Rect>,
    full: bool,
) -> Rect {
    if full {
        return screen;
    }
    let envelope = dock_rect(screen, vec2(width, 99.), x, y);
    // Hover zoom, launch feedback, tooltip, top grip and shadow.
    let mut bounds = Rect::from_min_max(
        envelope.min - vec2(12., 145.),
        envelope.max + vec2(12., 28.),
    );
    if let Some(p) = popup.filter(|p| p.is_positive()) {
        bounds = bounds.union(p.expand(4.));
    }
    bounds.intersect(screen)
}

/// Round outwards so the native window region never clips antialiasing.
/// Quantize small changes rather than rebuilding a GDI region every subpixel.
pub fn pixel_rect(
    rect: Rect,
    origin: eframe::egui::Pos2,
    ppp: f32,
    width: i32,
    height: i32,
) -> (i32, i32, i32, i32) {
    let (l, t, r, b) = pixel_rect_unclipped(rect, origin, ppp);
    (
        l.clamp(0, width),
        t.clamp(0, height),
        r.clamp(0, width),
        b.clamp(0, height),
    )
}

/// Like `pixel_rect`, for a shape that may reach past its window.
pub fn pixel_rect_unclipped(
    rect: Rect,
    origin: eframe::egui::Pos2,
    ppp: f32,
) -> (i32, i32, i32, i32) {
    let q = 2.;
    let lo = |v: f32| ((v * ppp / q).floor() * q) as i32;
    let hi = |v: f32| ((v * ppp / q).ceil() * q) as i32;
    (
        lo(rect.left() - origin.x),
        lo(rect.top() - origin.y),
        hi(rect.right() - origin.x),
        hi(rect.bottom() - origin.y),
    )
}

/// The maximum radius is half the shorter dimension. Changing roundness
/// cannot change the dock rectangle, icon sizes, layout, or its anchor.
pub fn dock_corner_radius(rect: Rect, roundness: u8) -> f32 {
    rect.width().min(rect.height()).max(0.0) * 0.5 * f32::from(roundness.min(100)) / 100.0
}

/// Native region geometry in physical pixels; diameter is the size of the
/// ellipse used by Win32 CreateRoundRectRgn (zero means a square rectangle).
/// Include it in the cache key so radius-only changes update the hit region.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HitRegion {
    pub bounds: (i32, i32, i32, i32),
    pub diameter: i32,
}

impl HitRegion {
    pub fn rect(bounds: (i32, i32, i32, i32)) -> Self {
        Self {
            bounds,
            diameter: 0,
        }
    }

    pub fn is_positive(&self) -> bool {
        let (l, t, r, b) = self.bounds;
        r > l && b > t
    }
}

/// Match the rounded visual dock, with a small outward margin for antialiasing.
pub fn dock_hit_region(
    rect: Rect,
    radius: f32,
    origin: eframe::egui::Pos2,
    ppp: f32,
    width: i32,
    height: i32,
) -> HitRegion {
    let bounds = pixel_rect(rect.expand(1.0), origin, ppp, width, height);
    let (l, t, r, b) = bounds;
    let max_diameter = (r - l).min(b - t).max(0);
    let diameter = if radius > 0.0 {
        (2.0 * (radius + 1.0) * ppp).floor() as i32
    } else {
        0
    };
    HitRegion {
        bounds,
        diameter: diameter.clamp(0, max_diameter),
    }
}

#[cfg(test)]
mod position_tests {
    use super::*;
    #[test]
    fn sliding_shape_keeps_its_size_when_the_window_clips_it() {
        // A dock 30 points above the top of its window.
        let dock = Rect::from_min_size(pos2(100.0, -30.0), vec2(600.0, 60.0));
        let full = pixel_rect_unclipped(dock, pos2(0.0, 0.0), 1.0);
        assert_eq!(full, (100, -30, 700, 30));
        assert_eq!(
            pixel_rect(dock, pos2(0.0, 0.0), 1.0, 800, 400),
            (100, 0, 700, 30)
        );
    }
    #[test]
    fn dock_roundness_changes_only_the_region_corner_diameter() {
        let rect = Rect::from_min_size(pos2(10.0, 10.0), vec2(400.0, 60.0));
        assert_eq!(dock_corner_radius(rect, 0), 0.0);
        assert_eq!(dock_corner_radius(rect, 50), 15.0);
        assert_eq!(dock_corner_radius(rect, 100), 30.0);
        assert_eq!(dock_corner_radius(rect, 255), 30.0);
        for ppp in [1.0, 1.25, 1.5, 2.0] {
            let region = |v| {
                dock_hit_region(
                    rect,
                    dock_corner_radius(rect, v),
                    pos2(0.0, 0.0),
                    ppp,
                    1000,
                    400,
                )
            };
            let square = region(0);
            let mid = region(50);
            let pill = region(100);
            assert_eq!(square.bounds, mid.bounds);
            assert_eq!(mid.bounds, pill.bounds);
            assert_eq!(square.diameter, 0);
            assert!(mid.diameter > 0 && pill.diameter > mid.diameter);
            let (l, t, r, b) = pill.bounds;
            assert!(pill.diameter <= (r - l).min(b - t));
        }
        let narrow = Rect::from_min_size(pos2(0.0, 0.0), vec2(12.0, 60.0));
        assert_eq!(dock_corner_radius(narrow, 100), 6.0);
    }

    #[test]
    fn compact_surface_contains_dock_through_appearance_changes() {
        let screen = Rect::from_min_size(pos2(0., 0.), vec2(1920., 1080.));
        for x in [0., 0.2, 0.5, 0.9, 1.] {
            for y in [0., 0.5, 1.] {
                let surface = compact_canvas(screen, 900., x, y, None, false);
                assert!(surface.area() < screen.area() / 3.);
                assert!(screen.contains_rect(surface));
                for (w, h) in [(300., 57.), (600., 67.), (900., 99.)] {
                    let dock = dock_rect(screen, vec2(w, h), x, y);
                    let visual =
                        Rect::from_min_max(dock.min - vec2(3., 110.), dock.max + vec2(3., 15.))
                            .intersect(screen);
                    assert!(
                        surface.contains_rect(visual),
                        "{x} {y} {surface:?} {visual:?}"
                    );
                }
                let anchor = dock_rect(screen, vec2(600., 116.), x, y);
                let popup = dock_popup(screen, anchor, None, 500., 550.);
                assert!(compact_canvas(screen, 900., x, y, Some(popup), false).contains_rect(popup));
                assert_eq!(
                    compact_canvas(screen, 900., x, y, Some(popup), true),
                    screen
                );
            }
        }
    }
    #[test]
    fn region_is_rounded_outward_at_fractional_dpi() {
        let r = Rect::from_min_max(pos2(10.7, 5.1), pos2(31.3, 22.9));
        for ppp in [1., 1.25, 1.5, 2.] {
            let (l, t, rr, b) = pixel_rect(r, pos2(0., 0.), ppp, 100, 100);
            assert!(l as f32 <= r.left() * ppp && t as f32 <= r.top() * ppp);
            assert!(rr as f32 >= r.right() * ppp && b as f32 >= r.bottom() * ppp);
        }
    }
    #[test]
    fn appearance_changes_do_not_move_frozen_popup() {
        let screen = Rect::from_min_size(pos2(0., 0.), vec2(1920., 1080.));
        let anchor = dock_rect(screen, vec2(600., 116.), 0.5, 1.);
        let first = dock_popup(screen, anchor, Some(1100.), 418., 484.);
        for icon in [28., 40., 60., 80.] {
            let _new_dock = dock_rect(screen, vec2(icon * 8., icon + 19.), 0.5, 1.);
            assert_eq!(dock_popup(screen, anchor, Some(1100.), 418., 484.), first);
        }
    }
    #[test]
    fn drag_is_clamped_on_every_edge() {
        let screen = Rect::from_min_size(pos2(0., 0.), vec2(1920., 1080.));
        let size = vec2(720., 80.);
        for center in [
            pos2(-500., -300.),
            pos2(3000., 2200.),
            pos2(0., 1080.),
            screen.center(),
        ] {
            let (x, y) = position_for_center(screen, size, center);
            assert!(screen.contains_rect(dock_rect(screen, size, x, y)));
        }
    }
    #[test]
    fn four_edge_presets_and_side_flyouts() {
        use crate::settings::DockEdge;
        let screen = Rect::from_min_size(pos2(-1920., 0.), vec2(1920., 1080.));
        for edge in DockEdge::ALL {
            let (x, y) = edge.anchor(0.5);
            let size = if edge.vertical() {
                vec2(80., 500.)
            } else {
                vec2(500., 80.)
            };
            let dock = dock_rect(screen, size, x, y);
            assert_eq!(nearest_edge(screen, dock.center()), edge);
            assert!(screen.contains_rect(dock));
            let popup = if edge.vertical() {
                side_popup(screen, dock, edge == DockEdge::Left, 418., 400.)
            } else {
                dock_popup(screen, dock, None, 418., 400.)
            };
            assert!(screen.contains_rect(popup) && !dock.intersects(popup));
            assert_eq!(transpose_rect(transpose_rect(dock)), dock);
        }
    }

    #[test]
    fn dragged_popups_stay_on_screen_and_off_the_dock() {
        let screen = Rect::from_min_size(pos2(-1920., 40.), vec2(1920., 1040.));
        for (x, y) in [(0.5, 1.0), (0.5, 0.0), (0.0, 0.5), (1.0, 0.5), (0.6, 0.4)] {
            let dock = dock_rect(screen, vec2(600., 60.), x, y);
            let base = dock_popup(screen, dock, None, 366., 443.);
            assert_eq!(moved_popup(screen, dock, base, Vec2::ZERO), base);
            for dx in (-2400..=2400).step_by(150) {
                for dy in (-1400..=1400).step_by(100) {
                    let r = moved_popup(screen, dock, base, vec2(dx as f32, dy as f32));
                    assert!(screen.contains_rect(r), "{r:?}");
                    assert!(!dock.intersects(r), "{dock:?} {r:?}");
                    assert!((r.size() - base.size()).length() < 0.01);
                }
            }
        }
    }
    #[test]
    fn popups_flip_below_a_top_dock_and_above_bottom_dock() {
        let screen = Rect::from_min_size(pos2(0., 0.), vec2(1000., 800.));
        let size = vec2(400., 80.);
        for y in [0., 0.5, 1.] {
            let dock = dock_rect(screen, size, 0.5, y);
            let p = dock_popup(screen, dock, None, 500., 550.);
            assert!(screen.contains_rect(p));
            assert!(!p.intersects(dock));
            assert!(p.height() > 0.);
        }
    }
}

#[cfg(test)]
#[test]
fn customizable_edge_gap_stays_inside_screen() {
    use crate::settings::DockEdge;
    let screen = Rect::from_min_size(pos2(-1920., 40.), vec2(1920., 1080.));
    for gap in [0.0, 6.0, 36.0] {
        for (edge, x, y) in [
            (DockEdge::Top, 0.5, 0.0),
            (DockEdge::Bottom, 0.5, 1.0),
            (DockEdge::Left, 0.0, 0.5),
            (DockEdge::Right, 1.0, 0.5),
        ] {
            let rect = dock_rect_margin(screen, vec2(200., 60.), x, y, edge, gap);
            assert!(screen.contains(rect.min) && screen.contains(rect.max));
            let actual = match edge {
                DockEdge::Top => rect.top() - screen.top(),
                DockEdge::Bottom => screen.bottom() - rect.bottom(),
                DockEdge::Left => rect.left() - screen.left(),
                DockEdge::Right => screen.right() - rect.right(),
            };
            assert!((actual - gap).abs() < 0.01);
        }
    }
}
